//! Copies a field from the GPU back to the CPU, where it can be exported and measured.

use distill_core::{SdfGrid, SparseField, parallel};
use futures_lite::future::block_on;

use crate::{
    BRICK_VOXELS, FieldFlags, SparseSdf,
    arrival::Mapped,
    format::{SDF_TEXEL_BYTES, sdf_values},
    sparse::BRICK_SIDE,
    wgpu_helpers::readback_buffer,
};

/// Why an answer or a field could not be read back from the GPU.
#[derive(Debug, thiserror::Error)]
pub enum ReadbackError {
    #[error("cannot map the readback buffer: {0}")]
    Map(#[source] wgpu::BufferAsyncError),
    #[error("cannot view the mapped readback buffer: {0}")]
    View(#[source] wgpu::MapRangeError),
    // `PollError` implements neither `Display` nor `Error`.
    #[error("waiting for the GPU failed: {0:?}")]
    Poll(wgpu::PollError),
    /// The field may have gaps near its surface, because there was not enough room for its bricks.
    /// Read it again once the run that fixes this is done.
    #[error("the field is not whole: its run ran out of bricks or its surface leaked")]
    NotWhole,
}

/// One layer of bricks in a sparse field's pool, while it is read back from the GPU. A layer is
/// [`BRICK_SIDE`] texels deep and covers the whole width and height of the pool's texture.
/// Reading one layer at a time keeps every buffer to the size of a layer, and means that all the
/// values are never held as floats at once.
pub(crate) struct PendingLayer {
    buffer: wgpu::Buffer,
    /// The layer's size in texels, along x and y.
    size: glam::UVec2,
    padded_row_bytes: u32,
    mapped: Mapped,
}

/// How many bricks are read before the work can pause.
const SLOTS_AT_ONCE: u32 = 256;

impl PendingLayer {
    /// Records a copy of layer `layer` of `texture`, a pool of bricks, into a buffer. Call
    /// [`Self::map`] once `encoder` is submitted.
    fn record(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        layer: u32,
    ) -> Self {
        let size = texture.size();
        let row_bytes = size.width * SDF_TEXEL_BYTES;
        // Each row in a buffer must start at a multiple of 256 bytes.
        let padded_row_bytes = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = readback_buffer(
            device,
            "distill brick layer readback",
            u64::from(padded_row_bytes) * u64::from(size.height) * u64::from(BRICK_SIDE),
        );
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer * BRICK_SIDE,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row_bytes),
                    rows_per_image: Some(size.height),
                },
            },
            wgpu::Extent3d {
                depth_or_array_layers: BRICK_SIDE,
                ..size
            },
        );
        Self {
            buffer,
            size: glam::UVec2::new(size.width, size.height),
            padded_row_bytes,
            mapped: Mapped::new(),
        }
    }

    /// Starts mapping the buffer. Call this once the copy is submitted.
    fn map(&self) {
        self.mapped.map(&self.buffer);
    }

    fn is_mapped(&self) -> bool {
        self.mapped.get().is_some()
    }

    /// Appends the values of the bricks at `slots` in this layer to `bricks`, in the model units
    /// of `grid`. Within each brick, x changes fastest. In a browser, this pauses so that the page
    /// can draw.
    ///
    /// # Panics
    ///
    /// Panics if the buffer has not been mapped yet.
    async fn read(
        &self,
        grid: &SdfGrid,
        slots: std::ops::Range<u32>,
        bricks: &mut Vec<f32>,
    ) -> Result<(), ReadbackError> {
        self.mapped
            .get()
            .expect("the copy has arrived")
            .clone()
            .map_err(ReadbackError::Map)?;
        let mapped = self
            .buffer
            .slice(..)
            .get_mapped_range()
            .map_err(ReadbackError::View)?;
        let across = self.size.x / BRICK_SIDE;
        let side = BRICK_SIDE as usize;
        let row = self.padded_row_bytes as usize;
        let image = row * self.size.y as usize;
        let texel = SDF_TEXEL_BYTES as usize;
        for slot in slots {
            if slot % SLOTS_AT_ONCE == 0 {
                parallel::pause().await;
            }
            let (x, y) = ((slot % across) * BRICK_SIDE, (slot / across) * BRICK_SIDE);
            for z in 0..side {
                for dy in 0..side {
                    let start = z * image + (y as usize + dy) * row + x as usize * texel;
                    sdf_values(grid, &mapped[start..start + side * texel], bricks);
                }
            }
        }
        Ok(())
    }
}

/// Copies `field` from the GPU to the CPU, to export or measure it.
///
/// This waits until the GPU has finished all the work submitted to `queue` so far, so it is for
/// tests and tools that can block. The app uses [`start_read_sparse`].
pub fn read_sparse(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    field: &SparseSdf,
) -> Result<SparseField, ReadbackError> {
    start_read_sparse(device, queue, field).wait(device)
}

/// Starts copying `field` from the GPU to the CPU, and does not wait for it. The copy is made after
/// all the work submitted to `queue` so far. Ask the [`PendingSparseRead`] when it is done.
pub fn start_read_sparse(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    field: &SparseSdf,
) -> PendingSparseRead {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("distill sparse readback"),
    });
    let copy = |encoder: &mut wgpu::CommandEncoder, buffer: &wgpu::Buffer| {
        let readback = readback_buffer(device, "distill sparse readback", buffer.size());
        encoder.copy_buffer_to_buffer(buffer, 0, &readback, 0, buffer.size());
        WordProbe::new(readback)
    };
    let coarse = copy(&mut encoder, field.coarse());
    let table = copy(&mut encoder, field.table());
    let counter = copy(&mut encoder, field.counter());
    let layers: Vec<_> = (0..field.pool_texture().size().depth_or_array_layers / BRICK_SIDE)
        .map(|layer| PendingLayer::record(device, &mut encoder, field.pool_texture(), layer))
        .collect();
    queue.submit([encoder.finish()]);
    for probe in [&coarse, &table, &counter] {
        probe.start();
    }
    for layer in &layers {
        layer.map();
    }
    PendingSparseRead {
        grid: *field.grid(),
        coarse,
        table,
        counter,
        layers,
        capacity: field.capacity(),
    }
}

/// A field that is on its way from the GPU to the CPU. [`start_read_sparse`] returns this. Call
/// [`Self::is_ready`] once a frame until it is true, and then [`Self::finish`].
pub struct PendingSparseRead {
    grid: SdfGrid,
    coarse: WordProbe,
    table: WordProbe,
    counter: WordProbe,
    /// The pool's layers of bricks.
    layers: Vec<PendingLayer>,
    capacity: u32,
}

impl PendingSparseRead {
    /// Whether the whole field has arrived. This does not wait. It returns an error if a part of
    /// the copy failed.
    pub fn is_ready(&self, device: &wgpu::Device) -> Result<bool, ReadbackError> {
        let probes = [&self.coarse, &self.table, &self.counter];
        let arrived = || {
            self.layers.iter().all(PendingLayer::is_mapped) && probes.iter().all(|p| p.is_mapped())
        };
        if !arrived() {
            device
                .poll(wgpu::PollType::Poll)
                .map_err(ReadbackError::Poll)?;
        }
        Ok(arrived())
    }

    /// Waits for the field. This is for tests and for tools that can block, which a browser cannot.
    pub fn wait(self, device: &wgpu::Device) -> Result<SparseField, ReadbackError> {
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(ReadbackError::Poll)?;
        // Another thread may be the one that sets these: see `WordProbe::wait`.
        for layer in &self.layers {
            layer.mapped.block();
        }
        for probe in [&self.coarse, &self.table, &self.counter] {
            probe.mapped.block();
        }
        block_on(self.finish())
    }

    /// The field, once it has arrived. In a browser, this pauses so that the page can draw.
    ///
    /// # Panics
    ///
    /// Panics if [`Self::is_ready`] has not returned true yet.
    pub async fn finish(self) -> Result<SparseField, ReadbackError> {
        let words = |probe: &WordProbe| probe.take().expect("the copy has arrived");
        let voxel_size = self.grid.voxel_size;
        let coarse = words(&self.coarse)?
            .into_iter()
            .map(|bits| f32::from_bits(bits) * voxel_size)
            .collect();
        let table = words(&self.table)?;
        let counter = words(&self.counter)?;
        let (count, flags) = (counter[0], FieldFlags(counter[1]));
        if count > self.capacity || !flags.is_whole() {
            return Err(ReadbackError::NotWhole);
        }
        let mut bricks = Vec::with_capacity(count as usize * BRICK_VOXELS as usize);
        let per_layer = self.layers.first().map_or(1, |layer| {
            (layer.size.x / BRICK_SIDE) * (layer.size.y / BRICK_SIDE)
        });
        for (index, layer) in self.layers.iter().enumerate() {
            let first = index as u32 * per_layer;
            if first >= count {
                break;
            }
            layer
                .read(&self.grid, 0..(count - first).min(per_layer), &mut bricks)
                .await?;
        }
        Ok(SparseField::from_parts(self.grid, coarse, table, bricks)
            .expect("the GPU's field has the layout SparseField reads")
            .leaked(flags.leaked()))
    }
}

/// A small buffer of words that is read back from the GPU without waiting. It holds the results
/// of a check such as [`crate::FaceCheck`]. Call [`Self::start`] once the encoder that fills it
/// is submitted, then [`Self::poll`] until it gives the words.
#[derive(Clone, Debug)]
pub(crate) struct WordProbe {
    buffer: wgpu::Buffer,
    mapped: Mapped,
}

impl WordProbe {
    /// Prepares to read back `buffer`, which must allow `MAP_READ`.
    pub(crate) fn new(buffer: wgpu::Buffer) -> Self {
        Self {
            buffer,
            mapped: Mapped::new(),
        }
    }

    /// The buffer that the words are read back from.
    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    /// Starts reading the words back, after the work submitted so far.
    pub(crate) fn start(&self) {
        self.mapped.map(&self.buffer);
    }

    /// Whether the words have arrived, or reading them has failed.
    pub(crate) fn is_mapped(&self) -> bool {
        self.mapped.get().is_some()
    }

    /// The words, if they have arrived. This does not poll the device.
    pub(crate) fn take(&self) -> Option<Result<Vec<u32>, ReadbackError>> {
        match self.mapped.get()? {
            Ok(()) => {}
            Err(error) => return Some(Err(ReadbackError::Map(error.clone()))),
        }
        let words = match self.buffer.slice(..).get_mapped_range() {
            Ok(view) => bytemuck::cast_slice(&view).to_vec(),
            Err(error) => return Some(Err(ReadbackError::View(error))),
        };
        self.buffer.unmap();
        Some(Ok(words))
    }

    /// Polls the device, and returns the words if they have arrived. This does not wait.
    pub(crate) fn poll(&self, device: &wgpu::Device) -> Option<Result<Vec<u32>, ReadbackError>> {
        if self.mapped.get().is_none()
            && let Err(error) = device.poll(wgpu::PollType::Poll)
        {
            return Some(Err(ReadbackError::Poll(error)));
        }
        self.take()
    }

    /// Holds up this thread until the words have arrived. This is for tests and for tools, as a browser
    /// does not allow it.
    pub(crate) fn wait(&self, device: &wgpu::Device) -> Result<Vec<u32>, ReadbackError> {
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(ReadbackError::Poll)?;
        // If another thread uses the GPU too, wgpu may have left it to that thread to say that the
        // buffer is mapped. It can still be about to do so.
        self.mapped.block();
        self.take().expect("the buffer is mapped")
    }

    /// Waits for the words like [`Self::wait`], but without holding up the page in a browser.
    pub(crate) async fn arrived(&self, device: &wgpu::Device) -> Result<Vec<u32>, ReadbackError> {
        self.mapped.wait(device).await?;
        self.take().expect("the buffer is mapped")
    }
}

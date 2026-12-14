//! Copying a sparse field back to the CPU.

use std::sync::{Arc, OnceLock};

use distill_core::{SdfGrid, sparse::SparseField};

use crate::{
    BRICK_SIDE, BRICK_VOXELS, SparseSdf,
    sparse::FieldFlags,
    voxelize::{SDF_TEXEL_BYTES, sdf_values},
};

/// Why an SDF could not be read back.
#[derive(Debug, thiserror::Error)]
pub enum ReadbackError {
    #[error("cannot map the readback buffer: {0}")]
    Map(#[source] wgpu::BufferAsyncError),
    #[error("cannot view the mapped readback buffer: {0}")]
    View(#[source] wgpu::MapRangeError),
    // PollError implements neither Display nor Error.
    #[error("waiting for the GPU failed: {0:?}")]
    Poll(wgpu::PollError),
    /// The field may have surface where it has no brick: its run ran out of bricks, or its
    /// surface reached past them. Read it again once the run that fixes it is done.
    #[error("the field is not whole: its run ran out of bricks or its surface leaked")]
    NotWhole,
}

/// One layer of bricks of a sparse field's pool on its way back from the GPU: [`BRICK_SIDE`]
/// texels deep, the whole atlas across. Read a layer at a time, so no buffer is larger than
/// a layer and the values are never held all at once as floats.
pub(crate) struct PendingLayer {
    buffer: wgpu::Buffer,
    /// Texels along x and y.
    size: glam::UVec2,
    padded_row_bytes: u32,
    /// Set by wgpu once the buffer is mapped, or has failed to be.
    mapped: Arc<OnceLock<Result<(), wgpu::BufferAsyncError>>>,
}

impl PendingLayer {
    /// Records copying layer `layer` of `texture`, a pool of bricks, into a buffer to read
    /// back: call [`Self::map`] once `encoder` is submitted.
    fn record(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        layer: u32,
    ) -> Self {
        let size = texture.size();
        let row_bytes = size.width * SDF_TEXEL_BYTES;
        // Buffer rows must start at multiples of 256 bytes.
        let padded_row_bytes = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill brick layer readback"),
            size: u64::from(padded_row_bytes) * u64::from(size.height) * u64::from(BRICK_SIDE),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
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
            mapped: Arc::new(OnceLock::new()),
        }
    }

    /// Starts mapping the buffer, once the copy is submitted.
    fn map(&self) {
        let set = Arc::clone(&self.mapped);
        self.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| _ = set.set(result));
    }

    fn is_mapped(&self) -> bool {
        self.mapped.get().is_some()
    }

    /// Appends the values of the bricks at `slots` of this layer, in model units of `grid`,
    /// to `bricks`: each brick's texels, x fastest.
    ///
    /// # Panics
    ///
    /// Before the buffer is mapped.
    fn read(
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

/// Copies `field` to the CPU. Blocks until the GPU has finished all work submitted to
/// `queue` so far.
pub fn read_sparse(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    field: &SparseSdf,
) -> Result<SparseField, ReadbackError> {
    let (pending, submission) = start_sparse(device, queue, field);
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: None,
        })
        .map_err(ReadbackError::Poll)?;
    pending.finish()
}

/// Starts copying `field` to the CPU, after all work submitted to `queue` so far, without
/// waiting for it: see [`PendingSparseRead`].
pub fn start_read_sparse(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    field: &SparseSdf,
) -> PendingSparseRead {
    start_sparse(device, queue, field).0
}

/// A sparse field on its way back from the GPU, from [`start_read_sparse`]: its coarse
/// grid, its table, its bricks' count and its pool.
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
    /// Whether every copy has arrived, or one failed to: checks `device` without waiting.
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

    /// The field.
    ///
    /// # Panics
    ///
    /// Before [`Self::is_ready`] says so.
    pub fn finish(self) -> Result<SparseField, ReadbackError> {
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
            layer.read(&self.grid, 0..(count - first).min(per_layer), &mut bricks)?;
        }
        Ok(SparseField::from_parts(self.grid, coarse, table, bricks)
            .expect("the GPU's field has the layout SparseField reads")
            .leaked(flags.leaked()))
    }
}

/// Starts copying `field` back, giving it with the submission that makes it.
fn start_sparse(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    field: &SparseSdf,
) -> (PendingSparseRead, wgpu::SubmissionIndex) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("distill sparse readback"),
    });
    let copy = |encoder: &mut wgpu::CommandEncoder, buffer: &wgpu::Buffer| {
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill sparse readback"),
            size: buffer.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(buffer, 0, &readback, 0, buffer.size());
        WordProbe::new(readback)
    };
    let coarse = copy(&mut encoder, field.coarse());
    let table = copy(&mut encoder, field.table());
    let counter = copy(&mut encoder, field.counter());
    let layers: Vec<_> = (0..field.pool_texture().size().depth_or_array_layers / BRICK_SIDE)
        .map(|layer| PendingLayer::record(device, &mut encoder, field.pool_texture(), layer))
        .collect();
    let submission = queue.submit([encoder.finish()]);
    for probe in [&coarse, &table, &counter] {
        probe.start();
    }
    for layer in &layers {
        layer.map();
    }
    let pending = PendingSparseRead {
        grid: *field.grid(),
        coarse,
        table,
        counter,
        layers,
        capacity: field.capacity(),
    };
    (pending, submission)
}

/// A small buffer of words on its way back from the GPU, read without waiting: what a
/// check such as [`crate::FaceCheck`] found. Call [`Self::start`] once the encoder that
/// fills it is submitted, then [`Self::poll`] until it gives the words.
#[derive(Clone, Debug)]
pub(crate) struct WordProbe {
    buffer: wgpu::Buffer,
    /// Set by wgpu once the buffer is mapped, or has failed to be.
    mapped: Arc<OnceLock<Result<(), wgpu::BufferAsyncError>>>,
}

impl WordProbe {
    /// Reads back `buffer`, which must allow `MAP_READ`.
    pub(crate) fn new(buffer: wgpu::Buffer) -> Self {
        Self {
            buffer,
            mapped: Arc::new(OnceLock::new()),
        }
    }

    /// The buffer the words are read back from.
    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    /// Starts reading the words back, after the work submitted so far.
    pub(crate) fn start(&self) {
        let mapped = self.mapped.clone();
        self.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                _ = mapped.set(result);
            });
    }

    /// Whether the words have arrived, or failed to.
    pub(crate) fn is_mapped(&self) -> bool {
        self.mapped.get().is_some()
    }

    /// The words, if they have arrived, without polling the device.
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

    /// The words once they are back, without waiting for them.
    pub(crate) fn poll(&self, device: &wgpu::Device) -> Option<Result<Vec<u32>, ReadbackError>> {
        if self.mapped.get().is_none()
            && let Err(error) = device.poll(wgpu::PollType::Poll)
        {
            return Some(Err(ReadbackError::Poll(error)));
        }
        self.take()
    }

    /// Waits for the words. For tests and tools that block.
    pub(crate) fn wait(&self, device: &wgpu::Device) -> Result<Vec<u32>, ReadbackError> {
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(ReadbackError::Poll)?;
        self.poll(device)
            .expect("the GPU has finished, so the buffer is mapped")
    }
}

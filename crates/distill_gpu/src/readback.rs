//! Copying an SDF texture, or a sparse field, back to the CPU.

use std::sync::{Arc, OnceLock};

use distill_core::{SdfGrid, sparse::SparseField};

use crate::{
    BRICK_SIDE, BRICK_VOXELS, SparseSdf,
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
}

/// Copies an SDF texture made from [`crate::sdf_texture_descriptor`] for `grid` to the
/// CPU, in [`SdfGrid::linear_index`] order. Blocks until the GPU has finished all work
/// submitted to `queue` so far.
pub fn read_sdf(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    grid: &SdfGrid,
) -> Result<Vec<f32>, ReadbackError> {
    let (pending, submission) = start(device, queue, texture, grid);
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: None,
        })
        .map_err(ReadbackError::Poll)?;
    pending.finish()
}

/// Starts copying an SDF texture made from [`crate::sdf_texture_descriptor`] for `grid`
/// to the CPU, after all work submitted to `queue` so far, without waiting for it: see
/// [`PendingRead`].
pub fn start_read_sdf(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    grid: &SdfGrid,
) -> PendingRead {
    start(device, queue, texture, grid).0
}

/// An SDF on its way back from the GPU, from [`start_read_sdf`]. Once
/// [`Self::is_ready`], [`Self::finish`] gives its values without waiting; it can be sent
/// to another thread to do so, as copying them out takes a while on a large grid.
pub struct PendingRead {
    buffer: wgpu::Buffer,
    grid: SdfGrid,
    row_bytes: u32,
    padded_row_bytes: u32,
    /// Set by wgpu once the buffer is mapped, or has failed to be.
    mapped: Arc<OnceLock<Result<(), wgpu::BufferAsyncError>>>,
}

impl PendingRead {
    /// Whether the copy has arrived, or failed to: checks `device` without waiting.
    pub fn is_ready(&self, device: &wgpu::Device) -> Result<bool, ReadbackError> {
        if self.mapped.get().is_none() {
            device
                .poll(wgpu::PollType::Poll)
                .map_err(ReadbackError::Poll)?;
        }
        Ok(self.mapped.get().is_some())
    }

    /// The values, in [`SdfGrid::linear_index`] order.
    ///
    /// # Panics
    ///
    /// Before [`Self::is_ready`] says so.
    pub fn finish(self) -> Result<Vec<f32>, ReadbackError> {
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
        let mut values = Vec::with_capacity(self.grid.voxel_count());
        for row in mapped.chunks_exact(self.padded_row_bytes as usize) {
            sdf_values(&self.grid, &row[..self.row_bytes as usize], &mut values);
        }
        Ok(values)
    }
}

/// Starts the copy, giving it with the submission that makes it.
fn start(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    grid: &SdfGrid,
) -> (PendingRead, wgpu::SubmissionIndex) {
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("distill sdf readback"),
    });
    let pending = PendingRead::record(device, &mut encoder, texture, grid);
    let submission = queue.submit([encoder.finish()]);
    pending.map();
    (pending, submission)
}

impl PendingRead {
    /// Records copying `texture`, which holds one texel per voxel of `grid`, into a buffer
    /// to read back: call [`Self::map`] once `encoder` is submitted.
    fn record(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        grid: &SdfGrid,
    ) -> Self {
        let n = grid.resolution;
        let row_bytes = n.x * SDF_TEXEL_BYTES;
        // Buffer rows must start at multiples of 256 bytes.
        let padded_row_bytes = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill sdf readback"),
            size: u64::from(padded_row_bytes) * u64::from(n.y) * u64::from(n.z),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row_bytes),
                    rows_per_image: Some(n.y),
                },
            },
            texture.size(),
        );
        Self {
            buffer,
            grid: *grid,
            row_bytes,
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
    pool: PendingRead,
    capacity: u32,
}

impl PendingSparseRead {
    /// Whether every copy has arrived, or one failed to: checks `device` without waiting.
    pub fn is_ready(&self, device: &wgpu::Device) -> Result<bool, ReadbackError> {
        let probes = [&self.coarse, &self.table, &self.counter];
        let arrived = || self.pool.mapped.get().is_some() && probes.iter().all(|p| p.is_mapped());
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
        let count = words(&self.counter)?[0].min(self.capacity);
        let atlas = self.pool.grid.resolution / BRICK_SIDE;
        let pool = self.pool.finish()?;
        let side = BRICK_SIDE as usize;
        let mut bricks = Vec::with_capacity(count as usize * BRICK_VOXELS as usize);
        for slot in 0..count {
            let origin = glam::UVec3::new(
                slot % atlas.x,
                (slot / atlas.x) % atlas.y,
                slot / (atlas.x * atlas.y),
            ) * BRICK_SIDE;
            let n = (atlas * BRICK_SIDE).as_usizevec3();
            for z in 0..side {
                for y in 0..side {
                    let row = (origin.x as usize)
                        + (origin.y as usize + y) * n.x
                        + (origin.z as usize + z) * n.x * n.y;
                    bricks.extend_from_slice(&pool[row..row + side]);
                }
            }
        }
        Ok(SparseField::from_parts(self.grid, coarse, table, bricks)
            .expect("the GPU's field has the layout SparseField reads"))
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
    let size = field.pool_texture().size();
    // The pool read as a grid of its texels, so its values come back in model units.
    let atlas = SdfGrid {
        resolution: glam::UVec3::new(size.width, size.height, size.depth_or_array_layers),
        ..*field.grid()
    };
    let pool = PendingRead::record(device, &mut encoder, field.pool_texture(), &atlas);
    let submission = queue.submit([encoder.finish()]);
    for probe in [&coarse, &table, &counter] {
        probe.start();
    }
    pool.map();
    let pending = PendingSparseRead {
        grid: *field.grid(),
        coarse,
        table,
        counter,
        pool,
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

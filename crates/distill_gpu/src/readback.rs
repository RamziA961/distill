//! Copying an SDF texture back to the CPU.

use std::sync::mpsc;

use distill_core::SdfGrid;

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
    let n = grid.resolution;
    let row_bytes = n * size_of::<f32>() as u32;
    // Buffer rows must start at multiples of 256 bytes.
    let padded_row_bytes = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);

    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("distill sdf readback"),
        size: u64::from(padded_row_bytes) * u64::from(n) * u64::from(n),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("distill sdf readback"),
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row_bytes),
                rows_per_image: Some(n),
            },
        },
        texture.size(),
    );
    let submission = queue.submit([encoder.finish()]);

    let (sender, receiver) = mpsc::channel();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| _ = sender.send(result));
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: None,
        })
        .map_err(ReadbackError::Poll)?;
    receiver
        .recv()
        .expect("the map callback runs during the poll")
        .map_err(ReadbackError::Map)?;

    let mapped = buffer
        .slice(..)
        .get_mapped_range()
        .map_err(ReadbackError::View)?;
    let mut values = Vec::with_capacity(grid.voxel_count());
    for row in mapped.chunks_exact(padded_row_bytes as usize) {
        values.extend_from_slice(bytemuck::cast_slice(&row[..row_bytes as usize]));
    }
    Ok(values)
}

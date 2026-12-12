//! Copying a field back to the CPU without waiting for the GPU.

use distill_core::SdfGrid;
use distill_gpu::{read_sdf, sdf_texture_descriptor, start_read_sdf};
use glam::{UVec3, Vec3};

use super::{gpu, voxels};

#[test]
fn a_copy_started_without_waiting_arrives_whole() {
    let Some((device, queue)) = gpu() else {
        return;
    };
    // Rows of 20 values are 80 bytes, padded to 256 in the copy; a box, so rows, layers
    // and their counts cannot be confused.
    let grid = SdfGrid {
        min: Vec3::ZERO,
        voxel_size: 1.0,
        resolution: UVec3::new(20, 13, 7),
    };
    let mut descriptor = sdf_texture_descriptor(&grid);
    // The test writes the field from the CPU, which the app never does.
    descriptor.usage |= wgpu::TextureUsages::COPY_DST;
    let texture = device.create_texture(&descriptor);
    let field: Vec<f32> = voxels(&grid)
        .map(|v| grid.voxel_center(v).dot(Vec3::new(1.0, 100.0, 10_000.0)))
        .collect();
    let n = grid.resolution;
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&field),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(n.x * 4),
            rows_per_image: Some(n.y),
        },
        texture.size(),
    );

    let pending = start_read_sdf(&device, &queue, &texture, &grid);
    let mut polls = 0;
    while !pending.is_ready(&device).unwrap() {
        polls += 1;
        assert!(polls < 10_000, "the copy never arrived");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    // Finished on another thread, as the app does.
    let values = std::thread::spawn(move || pending.finish().unwrap())
        .join()
        .unwrap();
    assert_eq!(values, field);
    assert_eq!(read_sdf(&device, &queue, &texture, &grid).unwrap(), field);
}

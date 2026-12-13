//! Copying a field back to the CPU without waiting for the GPU.

use distill_core::SdfGrid;
use distill_gpu::{read_sdf, sdf_texture_descriptor, start_read_sdf};
use glam::{UVec3, Vec3};

use super::{gpu, voxels, write_sdf};

#[test]
fn a_copy_started_without_waiting_arrives_whole() {
    let (device, queue) = gpu();
    // Rows of 20 values are 40 bytes, padded to 256 in the copy; a box, so rows, layers
    // and their counts cannot be confused. Voxels not a unit wide, so the conversion
    // between model units and voxels shows.
    let grid = SdfGrid {
        min: Vec3::ZERO,
        voxel_size: 0.25,
        resolution: UVec3::new(20, 13, 7),
    };
    let mut descriptor = sdf_texture_descriptor(&grid);
    // The test writes the field from the CPU, which the app never does.
    descriptor.usage |= wgpu::TextureUsages::COPY_DST;
    let texture = device.create_texture(&descriptor);
    // Each voxel's index, in voxels: whole numbers under 2048, which half floats hold
    // exactly, and each different.
    let field: Vec<f32> = voxels(&grid)
        .map(|v| grid.linear_index(v) as f32 * grid.voxel_size)
        .collect();
    write_sdf(&queue, &texture, &grid, &field);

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

//! Finding where a field reaches its grid's faces.

use distill_core::SdfGrid;
use distill_gpu::{FaceCheck, sdf_texture_descriptor};
use glam::{UVec3, Vec3};

use super::{gpu, voxels};

#[test]
fn each_face_gives_its_lowest_value() {
    let Some((device, queue)) = gpu() else {
        return;
    };
    // A box, so the faces' sizes differ and an axis mixed up shows.
    let grid = SdfGrid {
        min: Vec3::ZERO,
        voxel_size: 1.0,
        resolution: UVec3::new(20, 13, 7),
    };
    let mut descriptor = sdf_texture_descriptor(&grid);
    descriptor.usage |= wgpu::TextureUsages::COPY_DST;
    let texture = device.create_texture(&descriptor);
    // A plane leaning across every axis, so each face's lowest value is at one corner of
    // it, and below zero on the faces it crosses.
    let field = |p: Vec3| p.dot(Vec3::new(1.0, 2.0, -3.0)) - 4.0;
    let values: Vec<f32> = voxels(&grid).map(|v| field(grid.voxel_center(v))).collect();
    let n = grid.resolution;
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&values),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(n.x * 4),
            rows_per_image: Some(n.y),
        },
        texture.size(),
    );

    let check = FaceCheck::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let mut encoder = device.create_command_encoder(&Default::default());
    let view = texture.create_view(&Default::default());
    let probe = check.record(&device, &mut encoder, &grid, &view);
    queue.submit([encoder.finish()]);
    probe.start();
    let minimums = probe.wait(&device).unwrap();

    let expected: [f32; 6] = std::array::from_fn(|face| {
        let (axis, high) = (face / 2, face % 2 == 1);
        voxels(&grid)
            .filter(|v| v[axis] == if high { n[axis] - 1 } else { 0 })
            .map(|v| field(grid.voxel_center(v)))
            .fold(f32::INFINITY, f32::min)
    });
    assert_eq!(minimums, expected);
    assert!(expected.iter().any(|&m| m > 0.0) && expected.iter().any(|&m| m < 0.0));
}

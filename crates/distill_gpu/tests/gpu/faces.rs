//! Finding where a field reaches its grid's faces.

use distill_core::SdfGrid;
use distill_gpu::{FaceCheck, FaceReport, NEAR_VOXELS, sdf_texture_descriptor};
use glam::{UVec3, Vec3};

use super::{gpu, voxels};

/// A box of a grid, so the faces' sizes differ and an axis mixed up shows.
const GRID: SdfGrid = SdfGrid {
    min: Vec3::ZERO,
    voxel_size: 1.0,
    resolution: UVec3::new(20, 13, 7),
};

/// What a [`FaceCheck`] finds of `field` sampled on `grid`.
fn check(grid: &SdfGrid, field: impl Fn(Vec3) -> f32) -> Option<FaceReport> {
    let (device, queue) = gpu()?;
    let mut descriptor = sdf_texture_descriptor(grid);
    descriptor.usage |= wgpu::TextureUsages::COPY_DST;
    let texture = device.create_texture(&descriptor);
    let values: Vec<f32> = voxels(grid).map(|v| field(grid.voxel_center(v))).collect();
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
    let probe = check.record(&device, &mut encoder, grid, &view);
    queue.submit([encoder.finish()]);
    probe.start();
    Some(probe.wait(&device).unwrap())
}

#[test]
fn each_face_gives_its_lowest_value() {
    // A plane leaning across every axis, so each face's lowest value is at one corner of
    // it, and below zero on the faces it crosses.
    let field = |p: Vec3| p.dot(Vec3::new(1.0, 2.0, -3.0)) - 4.0;
    let Some(report) = check(&GRID, field) else {
        return;
    };
    let (grid, n) = (GRID, GRID.resolution);
    let expected: [f32; 6] = std::array::from_fn(|face| {
        let (axis, high) = (face / 2, face % 2 == 1);
        voxels(&grid)
            .filter(|v| v[axis] == if high { n[axis] - 1 } else { 0 })
            .map(|v| field(grid.voxel_center(v)))
            .fold(f32::INFINITY, f32::min)
    });
    assert_eq!(report.lowest, expected);
    assert!(expected.iter().any(|&m| m > 0.0) && expected.iter().any(|&m| m < 0.0));
}

/// The voxels whose value `field` puts under `NEAR_VOXELS` voxels on [`GRID`], boxed: from
/// the lowest index along each axis to one past the highest.
fn near_box(field: impl Fn(Vec3) -> f32) -> Option<(UVec3, UVec3)> {
    let near: Vec<UVec3> = voxels(&GRID)
        .filter(|&v| field(GRID.voxel_center(v)) < NEAR_VOXELS * GRID.voxel_size)
        .collect();
    (!near.is_empty()).then(|| {
        let min = near.iter().fold(UVec3::MAX, |a, &v| a.min(v));
        let max = near.iter().fold(UVec3::ZERO, |a, &v| a.max(v + 1));
        (min, max)
    })
}

#[test]
fn the_voxels_near_the_surface_or_inside_are_boxed() {
    // A ball off the grid's centre, so each side of its box is at its own index.
    let centre = Vec3::new(9.0, 6.5, 3.5);
    let field = |p: Vec3| p.distance(centre) - 0.8;
    let Some(report) = check(&GRID, field) else {
        return;
    };
    assert_eq!(report.near, near_box(field));
    // The box reaches past the solid, 0.8 from the centre, to values of two voxels, 2.8
    // from it, and stays clear of every face.
    let bounds = report.near_bounds(&GRID).unwrap();
    assert!(bounds.min.cmple(centre - 2.5).all() && bounds.max.cmpge(centre + 2.5).all());
    assert!(
        (0..6).all(|face| !report.is_near(face, &GRID)),
        "{:?}",
        report.lowest
    );
}

/// A field with no solid can still come near the surface: a part a step thinned to
/// nothing leaves values just over zero, and the box holds them, as a face would count
/// them as near.
#[test]
fn values_just_over_zero_are_boxed_though_nothing_is_solid() {
    let centre = Vec3::new(9.0, 6.5, 3.5);
    let field = |p: Vec3| p.distance(centre).max(0.5);
    let Some(report) = check(&GRID, field) else {
        return;
    };
    assert!(report.near.is_some());
    assert_eq!(report.near, near_box(field));
}

#[test]
fn a_field_far_from_its_surface_has_no_box() {
    let Some(report) = check(&GRID, |p| p.x + 3.0) else {
        return;
    };
    assert_eq!(report.near, None);
    assert_eq!(report.lowest[0], 3.5);
    assert!(!report.is_near(0, &GRID));
}

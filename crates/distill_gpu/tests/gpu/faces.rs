//! Finding where a field reaches its grid's faces.

use distill_core::SdfGrid;
use distill_gpu::{FaceCheck, FaceReport, sdf_texture_descriptor};
use glam::{UVec3, Vec3};

use super::{gpu, voxels, write_sdf};

/// A box of a grid, so the faces' sizes differ and an axis mixed up shows.
const GRID: SdfGrid = SdfGrid {
    min: Vec3::ZERO,
    voxel_size: 1.0,
    resolution: UVec3::new(20, 13, 7),
};

/// What a [`FaceCheck`] finds of `field` sampled on `grid`.
fn check(grid: &SdfGrid, field: impl Fn(Vec3) -> f32) -> FaceReport {
    let (device, queue) = gpu();
    let mut descriptor = sdf_texture_descriptor(grid);
    descriptor.usage |= wgpu::TextureUsages::COPY_DST;
    let texture = device.create_texture(&descriptor);
    let values: Vec<f32> = voxels(grid).map(|v| field(grid.voxel_center(v))).collect();
    write_sdf(&queue, &texture, grid, &values);

    let check = FaceCheck::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let mut encoder = device.create_command_encoder(&Default::default());
    let view = texture.create_view(&Default::default());
    let probe = check.record(&device, &mut encoder, grid, &view);
    queue.submit([encoder.finish()]);
    probe.start();
    probe.wait(&device).unwrap()
}

#[test]
fn each_face_gives_its_lowest_value() {
    // A plane leaning across every axis, so each face's lowest value is at one corner of
    // it, and below zero on the faces it crosses.
    let field = |p: Vec3| p.dot(Vec3::new(1.0, 2.0, -3.0)) - 4.0;
    let report = check(&GRID, field);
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

/// The voxels `field` puts inside on [`GRID`], boxed: from the lowest index along each axis
/// to one past the highest.
fn solid_box(field: impl Fn(Vec3) -> f32) -> Option<(UVec3, UVec3)> {
    let inside: Vec<UVec3> = voxels(&GRID)
        .filter(|&v| field(GRID.voxel_center(v)) < 0.0)
        .collect();
    (!inside.is_empty()).then(|| {
        let min = inside.iter().fold(UVec3::MAX, |a, &v| a.min(v));
        let max = inside.iter().fold(UVec3::ZERO, |a, &v| a.max(v + 1));
        (min, max)
    })
}

#[test]
fn the_voxels_inside_are_boxed() {
    // A ball off the grid's centre, so each side of its box is at its own index.
    let centre = Vec3::new(9.0, 6.5, 3.5);
    let field = |p: Vec3| p.distance(centre) - 1.8;
    let report = check(&GRID, field);
    assert_eq!(report.solid, solid_box(field));
    // The box holds the ball's voxels and no more, and the ball reaches no face.
    let bounds = report.solid_bounds(&GRID).unwrap();
    assert!(bounds.min.cmpge(centre - 2.5).all() && bounds.max.cmple(centre + 2.5).all());
    assert!(bounds.min.cmple(centre - 1.0).all() && bounds.max.cmpge(centre + 1.0).all());
    assert!(
        (0..6).all(|face| !report.touches(face)),
        "{:?}",
        report.lowest
    );
}

/// The box is found from the sign alone: values just over zero, as a part a step thinned
/// to nothing leaves, or a field scaled down far from its surface has, are not solid.
#[test]
fn values_just_over_zero_are_not_solid() {
    let centre = Vec3::new(9.0, 6.5, 3.5);
    let report = check(&GRID, |p| p.distance(centre).max(0.01) * 0.01);
    assert_eq!(report.solid, None);
    assert!((0..6).all(|face| !report.touches(face)));
}

#[test]
fn a_solid_reaching_a_face_touches_it() {
    let report = check(&GRID, |p| p.x - 3.0);
    assert!(
        report.touches(0) && !report.touches(1),
        "{:?}",
        report.lowest
    );
    let (min, max) = report.solid.unwrap();
    assert_eq!(min, UVec3::ZERO);
    assert_eq!(max, UVec3::new(3, GRID.resolution.y, GRID.resolution.z));
}

#[test]
fn a_surface_just_past_a_face_is_headed_for() {
    // A plane just past +x, its solid beyond: the face's values fall towards it.
    let report = check(&GRID, |p| 20.2 - p.x);
    // On +x, a voxel past the face's centres at 19.5: 0.7 there, 1.7 a voxel in.
    assert!((report.past[1] + 0.3).abs() < 2e-3, "{:?}", report.past);
    assert!(report.heads_past(1));
    // Elsewhere the values rise past the face, or hold across it.
    assert!(
        [0, 2, 3, 4, 5].iter().all(|&face| !report.heads_past(face)),
        "{:?}",
        report.past
    );
}

//! Tests finding where a field reaches the faces of its grid.

use distill_core::{Field, SdfGrid, SparseField};
use distill_gpu::{FaceCheck, FaceReport, SparseSdf};
use glam::{UVec3, Vec3};

use super::{gpu, voxels};

/// A grid with a different size along each axis, so that a mix-up between the axes shows.
const GRID: SdfGrid = SdfGrid {
    min: Vec3::ZERO,
    voxel_size: 1.0,
    resolution: UVec3::new(20, 13, 7),
};

/// What a [`FaceCheck`] finds for `field`, sampled on `grid` and stored as a sparse field.
fn check(grid: &SdfGrid, field: impl Fn(Vec3) -> f32) -> FaceReport {
    let (device, queue) = gpu();
    let values: Vec<f32> = voxels(grid).map(|v| field(grid.voxel_center(v))).collect();
    let sparse = SparseField::from_dense(&Field::new(*grid, &values).unwrap());
    let sparse = SparseSdf::upload(&device, &queue, &sparse).unwrap();

    let check = FaceCheck::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let mut encoder = device.create_command_encoder(&Default::default());
    let probe = check.record(&device, &mut encoder, &sparse);
    queue.submit([encoder.finish()]);
    probe.start();
    probe.wait(&device).unwrap()
}

#[test]
fn each_face_gives_its_lowest_value() {
    // A plane that slopes along every axis. The lowest value on each face is then at one of its
    // corners, and is below zero on the faces that the plane crosses.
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

/// The box of the voxels on [`GRID`] that `field` puts inside. It goes from the lowest index
/// along each axis to one past the highest.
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
    // A ball that is not centred in the grid, so that each side of its box is at a different
    // index.
    let centre = Vec3::new(9.0, 6.5, 3.5);
    let field = |p: Vec3| p.distance(centre) - 1.8;
    let report = check(&GRID, field);
    assert_eq!(report.solid, solid_box(field));
    // The box contains the ball's voxels and nothing else, and the ball does not reach any face.
    let bounds = report.solid_bounds(&GRID).unwrap();
    assert!(bounds.min.cmpge(centre - 2.5).all() && bounds.max.cmple(centre + 2.5).all());
    assert!(bounds.min.cmple(centre - 1.0).all() && bounds.max.cmpge(centre + 1.0).all());
    assert!(
        (0..6).all(|face| !report.touches(face)),
        "{:?}",
        report.lowest
    );
}

/// The box depends only on the sign of the values. Values just above zero are not solid. These
/// can be left where a step thinned a part away to nothing, or where a field was scaled down far
/// from its surface.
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
    // A plane just past +x, with the solid beyond it. The values fall towards that face.
    let report = check(&GRID, |p| 20.2 - p.x);
    // This is on +x, one voxel past the centres of the face's voxels at 19.5. The value is 0.7
    // on the face, and 1.7 one voxel further in.
    assert!((report.past[1] + 0.3).abs() < 2e-3, "{:?}", report.past);
    assert!(report.heads_past(1));
    // At the other faces, the values rise or stay the same past the face.
    assert!(
        [0, 2, 3, 4, 5].iter().all(|&face| !report.heads_past(face)),
        "{:?}",
        report.past
    );
}

//! Limits how far both meshes of some shapes may be from the true surface, so that a change that makes
//! exports worse is noticed. The shapes stand for what models are made of: edges, blends, holes, thin
//! parts and parts that nearly touch.
//!
//! The limits are a little above what was measured. Lower them when the meshes get better.

use glam::Vec3Swizzles;

use super::*;

/// How a mesh differs from the surface that it was made from. Distances are in voxels.
#[derive(Clone, Copy, Debug)]
struct Error {
    /// How far the middles of the triangles are from the surface, on average.
    mean: f32,
    /// The same for the worst triangle.
    most: f32,
    /// The part of the mesh's area that faces more than 30 degrees away from the surface next to it, in
    /// percent. The usual mesh cuts off edges, so it always has some there.
    turned: f32,
}

impl Error {
    fn of(mesh: &TriangleMesh, grid: &SdfGrid, distance: &impl Fn(Vec3) -> f32) -> Self {
        let (mean, most) = faces_off(mesh, grid, distance);
        let reach = 0.01 * grid.voxel_size;
        let slope = |p: Vec3| {
            let along = |axis: Vec3| distance(p + reach * axis) - distance(p - reach * axis);
            Vec3::from(Vec3::AXES.map(along)).normalize_or_zero()
        };
        let (mut turned, mut area) = (0.0, 0.0);
        for triangle in mesh.iter_triangles() {
            let normal = triangle.area_normal();
            area += normal.length();
            if normal.dot(slope(triangle.centroid())) < 30f32.to_radians().cos() * normal.length() {
                turned += normal.length();
            }
        }
        Self {
            mean,
            most,
            turned: 100.0 * turned / area,
        }
    }

    fn is_within(self, limit: Self) -> bool {
        self.mean <= limit.mean && self.most <= limit.most && self.turned <= limit.turned
    }
}

/// Checks both meshes of the surface where `distance` is 0 against the limits for each. `parts` is how
/// many separate parts the usual one has, and then the exact one.
#[track_caller]
fn assert_within(distance: impl Fn(Vec3) -> f32, parts: [usize; 2], usual: Error, exact: Error) {
    let grid = grid(0.8);
    let made = meshes(&grid, &distance);
    let errors = made
        .each_ref()
        .map(|mesh| Error::of(mesh, &grid, &distance));
    eprintln!("usual: {:?}\nexact: {:?}", errors[0], errors[1]);
    assert_eq!(
        made.each_ref()
            .map(|mesh| block_on(MeshCheck::of(mesh)).parts),
        parts
    );
    for (error, limit) in errors.into_iter().zip([usual, exact]) {
        assert!(error.is_within(limit), "{error:?} is over {limit:?}");
    }
}

const fn error(mean: f32, most: f32, turned: f32) -> Error {
    Error { mean, most, turned }
}

/// The width of a voxel of the grid that the shapes are measured on.
fn voxel() -> f32 {
    grid(0.8).voxel_size
}

#[test]
fn a_ball() {
    let ball = |p: Vec3| p.length() - 0.6;
    assert_within(
        ball,
        [1, 1],
        error(0.025, 0.04, 0.0),
        error(0.01, 0.02, 0.0),
    );
}

#[test]
fn a_box() {
    assert_within(
        tilted_box,
        [1, 1],
        error(0.025, 0.55, 4.5),
        error(1e-4, 0.01, 0.01),
    );
}

/// At each end of the hole, one voxel in the sharp rim only touches the rest of the solid at a corner.
/// The usual mesh keeps it apart, as a speck, so it has three parts instead of one.
#[test]
fn a_box_with_a_hole_drilled_through() {
    let drilled = |p: Vec3| {
        let along = p.dot(axis());
        tilted_box(p).max(0.12 - (p - along * axis()).length())
    };
    assert_within(
        drilled,
        [3, 1],
        error(0.035, 0.55, 4.5),
        error(0.0015, 0.3, 0.1),
    );
}

/// The blend is between a ball and a box, and is as wide as `op_smooth_union` in the library makes it.
#[test]
fn a_blend() {
    let blend = |p: Vec3| {
        let (a, b) = (
            tilted_box(1.6 * p) / 1.6,
            (p - 0.35 * axis()).length() - 0.25,
        );
        let width = 0.15;
        let overlap = (width - (a - b).abs()).max(0.0) / width;
        a.min(b) - 0.25 * width * overlap * overlap
    };
    assert_within(
        blend,
        [1, 1],
        error(0.04, 0.65, 4.5),
        error(0.006, 0.05, 0.01),
    );
}

/// A wall two voxels thick has two surfaces close to each other.
#[test]
fn a_thin_shell() {
    let thickness = 2.0 * voxel();
    let shell = |p: Vec3| ((p.length() - 0.5).abs() - 0.5 * thickness).max(p.dot(axis()));
    assert_within(
        shell,
        [1, 1],
        error(0.045, 0.55, 3.5),
        error(0.011, 0.03, 0.01),
    );
}

/// Rods three voxels thick cross each other, which leaves an inner crease all around each crossing.
#[test]
fn a_lattice() {
    let radius = 1.5 * voxel();
    let lattice = |p: Vec3| {
        let turned = tilt().inverse() * p;
        let q = turned - 0.3 * (turned / 0.3).round();
        let rods = (q.truncate().length())
            .min(Vec2::new(q.y, q.z).length())
            .min(Vec2::new(q.z, q.x).length());
        (rods - radius).max(tilted_box(p))
    };
    assert_within(
        lattice,
        [1, 1],
        error(0.15, 0.6, 13.0),
        error(0.015, 0.35, 1.5),
    );
}

/// Two boxes lie next to each other with a gap of a voxel, as moving parts do that are printed together.
#[test]
fn parts_with_a_narrow_gap() {
    let gap = voxel();
    let parts = |p: Vec3| {
        let across = (tilt().inverse() * p).x;
        tilted_box(p).max(0.5 * gap - across.abs())
    };
    assert_within(
        parts,
        [2, 2],
        error(0.03, 0.55, 5.5),
        error(1e-4, 0.02, 0.01),
    );
}

/// The grid cannot show a pattern finer than its voxels, but the mesh still has to enclose a solid.
#[test]
fn a_pattern_that_is_too_fine_is_still_solid() {
    let grid = grid(0.8);
    let waves = Vec3::new(7.3, 9.1, 11.7) / grid.voxel_size;
    let pattern = |p: Vec3| {
        let waves = (waves * (p + 0.3 * p.yzx()))
            .to_array()
            .map(f32::sin)
            .iter()
            .sum::<f32>();
        (p.length() - 0.5).max(0.2 * grid.voxel_size * waves)
    };
    // This checks both meshes.
    meshes(&grid, pattern);
}

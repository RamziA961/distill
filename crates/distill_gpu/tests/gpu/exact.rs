//! Tests the exact distance to surfaces that are known from a formula, and the mesh made from it.

use distill_core::{Distances, SdfGrid, TriangleMesh};
use distill_gpu::ExactSurface;
use futures_lite::future::{block_on, poll_once};
use glam::Vec3;

use super::{
    UNCHANGED, compiled, gpu, grid_around, made, sampled,
    shapes::{cuboid, tilt},
};

/// The distance that the first step gets everywhere.
const BLANK: f32 = 20.0;

/// A grid of about 64 voxels along each side of a box around the origin.
fn grid() -> SdfGrid {
    grid_around(0.8, 64, 4)
}

/// The exact surface that `steps` make.
fn surface(steps: &[&str]) -> ExactSurface {
    let scripts: Vec<_> = (steps.iter()).map(|step| compiled(step)).collect();
    let values: Vec<_> = scripts.iter().map(|s| s.values(&[]).unwrap()).collect();
    let steps: Vec<_> = scripts.iter().zip(&values).collect();
    let (device, queue) = gpu();
    made(ExactSurface::new(&device, &queue, &steps, &grid(), BLANK))
}

/// Points all over the grid that lie on no voxel.
fn points() -> Vec<Vec3> {
    let grid = grid();
    (grid.indices().step_by(37))
        .map(|voxel| grid.voxel_center(voxel) + grid.voxel_size * Vec3::new(0.31, 0.17, -0.23))
        .collect()
}

/// Checks that `steps` give the distances of `expected`.
fn assert_gives(steps: &[&str], expected: impl Fn(Vec3) -> f32) {
    assert_gives_at(&points(), steps, expected);
}

/// Checks that `steps` give the distances of `expected` at `points`.
fn assert_gives_at(points: &[Vec3], steps: &[&str], expected: impl Fn(Vec3) -> f32) {
    let distances = made_at(&mut surface(steps), points);
    let off = (points.iter().zip(&distances)).map(|(p, d)| ((expected(*p) - d).abs(), p));
    let (most, at) = off.max_by(|one, other| one.0.total_cmp(&other.0)).unwrap();
    assert!(most < 1e-4, "off by {most} at {at}");
}

fn made_at(surface: &mut ExactSurface, points: &[Vec3]) -> Vec<f32> {
    made(surface.at(points))
}

/// Half the size of [`TILTED_BOX`].
const HALF: Vec3 = Vec3::new(0.5, 0.35, 0.4);

/// The distance to [`TILTED_BOX`].
fn tilted_box(p: Vec3) -> f32 {
    cuboid(tilt().inverse() * p, HALF)
}

const TILTED_BOX: &str = "import distill::sdf::{box, op_union};
    import distill::space::rotate;
    fn sdf(p: vec3<f32>, d: f32) -> f32 {
        let q = rotate(p, normalize(vec3<f32>(1.0, 2.0, 3.0)), 0.7);
        return op_union(d, box(q, vec3<f32>(0.5, 0.35, 0.4)));
    }";

/// Grows the model by its value.
const GROW: &str = "override by: f32 = 0.05;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - by; }";

/// Moves the model along x. This step never uses `d`.
const MOVE: &str = "import distill::script::sample_sdf;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(p - vec3<f32>(0.1, 0.0, 0.0)); }";

/// Joins the model with a copy of itself, and reads both besides `d`.
const DOUBLE: &str = "import distill::script::sample_sdf;
    fn sdf(p: vec3<f32>, d: f32) -> f32 {
        let copy = vec3<f32>(0.0, 0.15, 0.0);
        return min(sample_sdf(p + copy), min(d, sample_sdf(p - copy)));
    }";

/// What [`DOUBLE`] makes of a model.
fn double(model: impl Fn(Vec3) -> f32) -> impl Fn(Vec3) -> f32 {
    move |p| {
        let copies = [-0.15, 0.0, 0.15].map(|y| model(p + Vec3::Y * y));
        copies.into_iter().fold(f32::INFINITY, f32::min)
    }
}

#[test]
fn steps_run_in_order_with_their_values() {
    assert_gives(&[TILTED_BOX, GROW, GROW], |p| tilted_box(p) - 0.1);
}

/// Each of these steps reads its input beside the point too, so each runs the ones before it many
/// times over.
#[test]
fn steps_that_read_elsewhere_can_follow_each_other() {
    let moved = |p: Vec3| tilted_box(p - 0.1 * Vec3::X) - 0.05;
    assert_gives(&[TILTED_BOX, MOVE, GROW], moved);
    assert_gives(
        &[TILTED_BOX, MOVE, GROW, DOUBLE, DOUBLE],
        double(double(moved)),
    );
}

/// The GPU gets this many points in several submissions, which must not mix up their answers.
#[test]
fn a_step_can_read_elsewhere_at_very_many_points() {
    let grid = grid();
    let points: Vec<_> = (grid.indices().map(|v| grid.voxel_center(v))).collect();
    assert!(points.len() >= 1 << 18);
    let twice = |p: Vec3| tilted_box(p - 0.2 * Vec3::X);
    assert_gives_at(&points, &[TILTED_BOX, MOVE, MOVE], twice);
}

/// The distance after this is known even at the edges of the box, because blurring a flat field
/// changes nothing.
#[test]
fn a_blurred_slope_stays_the_same() {
    let slope = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return p.x + 0.5 * p.y; }";
    let blur = "import distill::script::blur;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return blur(p, 0.1); }";
    assert_gives(&[slope, blur, blur], |p| p.x + 0.5 * p.y);
}

/// Where this step reads depends on what it has just read. The first time it runs it gets wrong
/// answers, and asks at the wrong places.
#[test]
fn a_step_can_follow_what_it_reads() {
    let follow = "import distill::script::sample_sdf;
        fn sdf(p: vec3<f32>, d: f32) -> f32 {
            var q = p;
            for (var i = 0; i < 4; i++) { q.z += 0.3 * sample_sdf(q); }
            return sample_sdf(q);
        }";
    assert_gives(&[TILTED_BOX, follow], |p| {
        let mut q = p;
        for _ in 0..4 {
            q.z += 0.3 * tilted_box(q);
        }
        tilted_box(q)
    });
}

/// There is only room for a few reads of each point at first.
#[test]
fn a_step_can_read_as_often_as_it_likes() {
    let many = "import distill::script::sample_sdf;
        fn sdf(p: vec3<f32>, d: f32) -> f32 {
            var least = d;
            for (var i = 0; i < 100; i++) {
                least = min(least, sample_sdf(p + vec3<f32>(0.002 * f32(i), 0.0, 0.0)));
            }
            return least;
        }";
    assert_gives(&[TILTED_BOX, many], |p| {
        let reads = (0..100u8).map(|i| tilted_box(p + 0.002 * f32::from(i) * Vec3::X));
        reads.fold(f32::INFINITY, f32::min)
    });
}

/// Nothing is there before the first step, wherever it reads. The origin is checked too, because
/// memory that was never written looks like an answer for it.
#[test]
fn there_is_nothing_before_the_first_step() {
    let mut nothing = surface(&[]);
    let mut moved = surface(&[MOVE]);
    let at = [Vec3::ZERO, 0.1 * Vec3::X, Vec3::ONE];
    assert_eq!(made_at(&mut nothing, &at), [BLANK; 3]);
    let distances = made_at(&mut moved, &at);
    // Like on a grid, no distance is larger than the grid itself.
    let grid = grid();
    let diagonal = grid.voxel_size * grid.resolution.as_vec3().length();
    let is_far = |d: &f32| (d - diagonal).abs() < 1e-3;
    assert!(distances.iter().all(is_far), "{distances:?}");
}

/// The start of a script that gives a number which is not one. It is made from its bits, as a
/// compiler may leave out a calculation that can only give NaN.
const NAN: &str = "import distill::script::sample_sdf;
    fn nan(x: f32) -> f32 { return bitcast<f32>(bitcast<u32>(x) | 0x7fc00000u); }";

/// A script must not be able to put a hole in the mesh with a result that is not a number. The model
/// stays as the step before left it, also if the script never uses `d`.
#[test]
fn a_result_that_is_not_a_number_changes_nothing() {
    for otherwise in ["d", "sample_sdf(p)"] {
        let broken = format!(
            "{NAN} fn sdf(p: vec3<f32>, d: f32) -> f32 {{
                if (p.x > 0.1) {{ return nan(p.x); }}
                return {otherwise};
            }}"
        );
        assert_gives(&[TILTED_BOX, &broken], tilted_box);
    }
}

/// NaN does not equal itself, so a step that waits for the answer at such a point must not wait
/// forever.
#[test]
fn a_step_can_read_where_there_is_no_point() {
    let lost = format!(
        "{NAN} fn sdf(p: vec3<f32>, d: f32) -> f32 {{
            let nowhere = sample_sdf(vec3<f32>(p.x, nan(p.y), p.z));
            return select(d, d + 1.0, nowhere == 12345.0);
        }}"
    );
    assert_gives(&[TILTED_BOX, &lost], tilted_box);
}

/// The mesh that `steps` make. `distance` is the same surface, for the field that the grid holds.
fn mesh(steps: &[&str], distance: impl Fn(Vec3) -> f32) -> TriangleMesh {
    made(surface(steps).mesh(&sampled(&grid(), distance)))
}

/// How far the vertices of `mesh` are from the surface at most, in voxels.
fn vertices_off(mesh: &TriangleMesh, distance: impl Fn(Vec3) -> f32) -> f32 {
    let off = mesh.positions.iter().map(|p| distance(*p).abs());
    off.fold(0.0, f32::max) / grid().voxel_size
}

/// Steps that read many points must not round off the edges that were there before them.
#[test]
fn a_mesh_keeps_the_edges_from_before_a_heavy_step() {
    let heavy = "import distill::script::blur;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d + 1e-7 * blur(p, 0.05); }";
    let mesh = mesh(&[TILTED_BOX, heavy], tilted_box);
    let off = vertices_off(&mesh, tilted_box);
    assert!(off < 1e-3, "a vertex is {off} voxels off");
    for corner in 0..8 {
        let side = |bit: u32| if corner >> bit & 1 == 1 { 1.0 } else { -1.0 };
        let corner = tilt() * (HALF * Vec3::new(side(0), side(1), side(2)));
        let missed = mesh.positions.iter().map(|p| p.distance(corner));
        let missed = missed.fold(f32::INFINITY, f32::min) / grid().voxel_size;
        assert!(missed < 0.02, "a corner is missed by {missed} voxels");
    }
}

/// An app stops making a mesh by dropping it, which only works where it pauses.
#[test]
fn making_a_mesh_pauses() {
    let field = sampled(&grid(), tilted_box);
    let mut surface = surface(&[TILTED_BOX, UNCHANGED]);
    assert!(
        block_on(poll_once(surface.mesh(&field))).is_none(),
        "it never paused"
    );
}

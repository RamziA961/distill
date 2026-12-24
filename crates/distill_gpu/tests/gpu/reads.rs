//! How far from its input's surface a step reads where it matters: noted by a run where its
//! input did not hold what it read, and by a rough look, at cells' corners alone, before it
//! runs.

use distill_core::{Aabb, BRICK, Bvh, SdfGrid};
use distill_gpu::{
    Band, BrickTally, Depths, LookStep, ReadMap, Script, ScriptStep, SparseSdf, StepRunner,
    Voxelizer, interpolation_error,
};
use glam::{Quat, Vec3};

use super::{gpu, voxelize::cube};

/// A cube's half side, about the origin, tilted so no face lies along the grid.
const HALF: f32 = 0.75;

fn bvh() -> Bvh {
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    Bvh::build(&cube(Vec3::ZERO, HALF, tilt), 4).unwrap()
}

/// The grid the runs go over: the cube with room for a far shape, about 0.027 a voxel.
fn grid() -> SdfGrid {
    SdfGrid::fit(&Aabb::new(Vec3::splat(-2.5), Vec3::splat(2.5)), 192, 2).unwrap()
}

fn step<T>(
    build: impl Fn(
        &wgpu::Device,
        &StepRunner,
        &Script,
        &[(&str, f64)],
    ) -> Result<T, distill_gpu::ScriptError>,
    device: &wgpu::Device,
    runner: &StepRunner,
    source: &str,
    values: &[(&str, f64)],
) -> T {
    let script = Script::compile(source).unwrap_or_else(|e| panic!("{e}"));
    build(device, runner, &script, values).unwrap_or_else(|e| panic!("{e}"))
}

/// How far `source`, with `values`, reads where it matters when run once from the cube
/// voxelized to hold `input_band`, into a field holding the surface's band.
fn run_reads(source: &str, values: &[(&str, f64)], input_band: Band) -> Depths {
    let (device, queue) = gpu();
    let grid = grid();
    let runner = StepRunner::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let step = step(ScriptStep::new, &device, &runner, source, values);
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let (input, _) = voxelizer
        .voxelize(&device, &queue, &bvh(), &grid, input_band)
        .unwrap_or_else(|e| panic!("{e}"));
    let cells = (grid.resolution / BRICK + 1).element_product();
    let output = SparseSdf::new(&device, &grid, cells).unwrap();
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut tally = BrickTally::new(&device, 1);
    runner.run(
        &device,
        &mut encoder,
        &step,
        &input,
        input_band,
        &output,
        Band::SURFACE,
    );
    tally.record(&mut encoder, &output);
    let counts = tally.finish();
    queue.submit([encoder.finish()]);
    counts.start();
    counts.wait(&device).unwrap()[0].unheld
}

/// How far `source`, with `values`, reads where it matters, as a rough look at the cube
/// over a grid of cells about 0.094 a side finds it, for a run on a grid with voxels a
/// tenth as wide.
fn look_reads(source: &str, values: &[(&str, f64)]) -> ReadMap {
    let (device, queue) = gpu();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-3.0), Vec3::splat(3.0)), 512, 2).unwrap();
    let runner = StepRunner::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let step = step(LookStep::new, &device, &runner, source, values);
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let mut encoder = device.create_command_encoder(&Default::default());
    let input = voxelizer.voxelize_corners(&device, &mut encoder, &bvh(), &grid);
    let output = SparseSdf::new(&device, &grid, 0).unwrap();
    let mut tally = BrickTally::new(&device, 1);
    let fine = SdfGrid {
        voxel_size: grid.voxel_size / 10.0,
        ..grid
    };
    runner.run_corners(
        &device,
        &mut encoder,
        &step,
        &input,
        &output,
        interpolation_error(&fine),
    );
    tally.record(&mut encoder, &output);
    let counts = tally.finish();
    queue.submit([encoder.finish()]);
    counts.start();
    let count = counts.wait(&device).unwrap().remove(0);
    count.reads.expect("the look left a map")
}

const SHELL: &str = "override thickness: f32;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - thickness); }";

const OFFSET: &str = "override amount: f32;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }";

/// A box well away from the cube, at x = 2.
const FAR_BOX: &str = "import distill::sdf::box;
    fn sdf(p: vec3<f32>, d: f32) -> f32 {
        return min(d, box(p - vec3<f32>(2.0, 0.0, 0.0), vec3<f32>(0.2)));
    }";

/// A shell's inner wall lies 24 voxels in, past the band the cube holds: the run notes
/// that it read about that depth, give or take the band, and nothing outside. Held there,
/// with nothing between it and the surface, it reads nothing it did not hold; held deeper
/// alone, it notes the same again.
#[test]
fn a_run_notes_the_depths_it_read_past_its_input() {
    let grid = grid();
    let thickness = 24.0 * grid.voxel_size;
    let values = [("thickness", f64::from(thickness))];
    // Values off corners can be a voxel or more off.
    let slack = 1.5 * Band::SURFACE_VOXELS * grid.voxel_size;
    let wall = Depths::range(-thickness, -thickness);
    for held in [Band::SURFACE, Band::about(Depths::range(-56.0, -56.0))] {
        let unheld = run_reads(SHELL, &values, held);
        assert!(
            unheld.cover(&wall, slack) && wall.cover(&unheld, slack),
            "{unheld:?} read, holding {held:?}, thickness {thickness}"
        );
    }
    for held in [Depths::range(-27.0, 0.0), Depths::range(-27.0, -21.0)] {
        let unheld = run_reads(SHELL, &values, Band::about(held));
        assert_eq!(unheld, Depths::NONE, "holding {held:?}");
    }
}

/// Where a box far from the cube is the surface, the step reads the cube's field far out,
/// outside its bricks, but its result does not depend on it there: the run notes nothing.
#[test]
fn a_run_notes_nothing_it_does_not_depend_on() {
    assert_eq!(run_reads(FAR_BOX, &[], Band::SURFACE), Depths::NONE);
}

/// A step that reads the difference of two values 20 voxels apart, both outside the cube's
/// bricks: nudged up or down together they cancel, so only nudging them apart shows that
/// they matter.
#[test]
fn a_run_notes_values_that_matter_through_their_difference() {
    let reads = run_reads(
        "import distill::script::{sample_sdf, voxel_size};
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let o = vec3<f32>(20.0 * voxel_size(), 0.0, 0.0);
             return d + 0.25 * (sample_sdf(p + o) - sample_sdf(p - o));
         }",
        &[],
        Band::SURFACE,
    );
    assert!(!reads.is_none());
}

/// Rounding the corners' values to half floats moves a reading by about this much.
const ROUGH_SLACK: f32 = 0.01;

/// Whether `depths` are `expected`, give or take [`ROUGH_SLACK`].
fn assert_depths(depths: Depths, expected: &[[f32; 2]]) {
    let expected = expected.iter().fold(Depths::NONE, |all, &[low, high]| {
        all.and(Depths::range(low, high))
    });
    assert!(
        depths.cover(&expected, ROUGH_SLACK) && expected.cover(&depths, ROUGH_SLACK),
        "{depths:?}, not {expected:?}"
    );
}

/// An offset moves the surface outward by what it reads: the look finds it reads that far
/// outside for its surface, and that much further out for any other depth.
#[test]
fn a_look_finds_how_deep_an_offset_reads() {
    let reads = look_reads(OFFSET, &[("amount", 0.3)]);
    assert_depths(reads.read_for(0.0, 0.0), &[[0.3, 0.3]]);
    assert_depths(reads.read_for(0.5, 0.6), &[[0.8, 0.9]]);
    assert_depths(reads.read_for(-0.2, -0.2), &[[0.1, 0.1]]);
}

/// A shell's outer wall is its input's surface and its inner one its thickness inside: the
/// look finds it reads at both, and nothing between.
#[test]
fn a_look_finds_both_walls_of_a_shell() {
    let reads = look_reads(SHELL, &[("thickness", 0.3)]);
    assert_depths(reads.read_for(0.0, 0.0), &[[-0.3, -0.3], [0.0, 0.0]]);
    // Outside the solid, past the outer wall or in the hollow.
    assert_depths(reads.read_for(0.1, 0.1), &[[-0.4, -0.4], [0.1, 0.1]]);
}

/// A union with a shape far from the model, and a move, read the model's field only where
/// it is the surface, as deep as their own: neither reads further.
#[test]
fn a_look_finds_a_union_and_a_move_read_no_further() {
    for source in [
        FAR_BOX,
        "import distill::script::sample_sdf;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(p - vec3<f32>(0.5, 0.0, 0.0)); }",
    ] {
        let reads = look_reads(source, &[]);
        assert_depths(reads.read_for(0.0, 0.0), &[[0.0, 0.0]]);
        assert_depths(reads.read_for(0.2, 0.3), &[[0.2, 0.3]]);
    }
}

/// A step that reads far only where it blends in a shape reads the rest at its own depth: at
/// a depth the blend does not reach, nothing further.
#[test]
fn a_look_tells_the_depths_of_a_result_apart() {
    let reads = look_reads(
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return select(d, d - 0.4, d > 0.7); }",
        &[],
    );
    assert_depths(reads.read_for(-0.3, -0.3), &[[-0.3, -0.3]]);
    let further = reads.read_for(0.5, 0.5);
    assert!(
        further.cover(&Depths::range(0.9, 0.9), ROUGH_SLACK),
        "{further:?}"
    );
}

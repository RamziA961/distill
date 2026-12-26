//! How far from its input's surface a step reads where it matters: noted by a run where its
//! input did not hold what it read, and by a rough look, at cells' corners alone, before it
//! runs.

use distill_core::{Aabb, BRICK, Bvh, SdfGrid};
use distill_gpu::{
    Band, BrickTally, LookStep, Reads, Script, ScriptStep, ScriptValues, SparseSdf, StepRunner,
    Voxelizer, interpolation_error,
};
use glam::{Quat, Vec3};

use super::{gpu, record, voxelize::cube};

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
    build: impl Fn(&wgpu::Device, &StepRunner, &Script, ScriptValues) -> distill_gpu::Building<T>,
    device: &wgpu::Device,
    runner: &StepRunner,
    source: &str,
    values: &[(&str, f64)],
) -> T {
    let script = Script::compile(source).unwrap_or_else(|e| panic!("{e}"));
    let values = script.values(values).unwrap_or_else(|e| panic!("{e}"));
    build(device, runner, &script, values)
        .unless_refused()
        .unwrap_or_else(|e| panic!("{e}"))
}

/// How far `source`, with `values`, reads where it matters when run once from the cube
/// voxelized to hold `input_band`, into a field holding the surface's band.
fn run_reads(source: &str, values: &[(&str, f64)], input_band: Band) -> Reads {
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
    record(
        &device,
        &mut encoder,
        &runner.work(
            &device,
            &step,
            input.banded(input_band),
            output.banded(Band::SURFACE),
        ),
    );
    tally.record(&mut encoder, &output);
    let counts = tally.finish();
    queue.submit([encoder.finish()]);
    counts.start();
    counts.wait(&device).unwrap()[0].reads
}

/// How far `source`, with `values`, reads where it matters, as a rough look at the cube
/// over a grid of cells about 0.094 a side finds it, for a run on a grid with voxels a
/// tenth as wide.
fn look_reads(source: &str, values: &[(&str, f64)]) -> Reads {
    let (device, queue) = gpu();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-3.0), Vec3::splat(3.0)), 512, 2).unwrap();
    let runner = StepRunner::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let step = step(LookStep::new, &device, &runner, source, values);
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let mut encoder = device.create_command_encoder(&Default::default());
    let input = voxelizer.voxelize_corners(&device, &mut encoder, &bvh(), &grid, Band::SURFACE);
    let output = SparseSdf::new(&device, &grid, 0).unwrap();
    let mut tally = BrickTally::new(&device, 1);
    let fine = SdfGrid {
        voxel_size: grid.voxel_size / 10.0,
        ..grid
    };
    record(
        &device,
        &mut encoder,
        &runner.corners_work(
            &device,
            &step,
            &input,
            output.banded(Band::SURFACE),
            interpolation_error(&fine),
        ),
    );
    tally.record(&mut encoder, &output);
    let counts = tally.finish();
    queue.submit([encoder.finish()]);
    counts.start();
    counts.wait(&device).unwrap()[0].reads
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
/// that it read that far inside, give or take the band, and nothing outside. Held that
/// deep, it reads nothing it did not hold.
#[test]
fn a_run_notes_how_far_it_read_past_its_input() {
    let grid = grid();
    let thickness = 24.0 * grid.voxel_size;
    let values = [("thickness", f64::from(thickness))];
    let reads = run_reads(SHELL, &values, Band::SURFACE);
    let band = Band::SURFACE.inside * grid.voxel_size;
    assert!(
        (reads.inside - thickness).abs() <= band,
        "{reads:?}, thickness {thickness}"
    );
    assert_eq!(reads.outside, 0.0, "{reads:?}");

    let held = Band {
        inside: 24.0 + 2.0 * Band::SURFACE.inside,
        outside: Band::SURFACE.outside,
    };
    assert_eq!(run_reads(SHELL, &values, held), Reads::default());
}

/// A blur averages so many values that none matters much alone, and still the run notes how far
/// it read, both ways. Held as far as it reaches, it reads nothing it did not hold.
#[test]
fn a_run_notes_how_far_a_blur_read() {
    let radius = 16.0;
    let blur = "import distill::script::{blur, voxel_size};
         override radius: f32;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return blur(p, radius * voxel_size()); }";
    let values = [("radius", radius)];
    let reads = run_reads(blur, &values, Band::SURFACE);
    let furthest = (radius as f32 + 2.0 * Band::SURFACE.outside) * grid().voxel_size;
    for read in [reads.inside, reads.outside] {
        assert!(
            read > 0.5 * furthest && read <= furthest,
            "{reads:?}, {furthest}"
        );
    }
    let held = Band {
        inside: 32.0,
        outside: 32.0,
    };
    assert_eq!(run_reads(blur, &values, held), Reads::default());
}

/// Where a box far from the cube is the surface, the step reads the cube's field far out,
/// outside its bricks, but its result does not depend on it there: the run notes nothing.
#[test]
fn a_run_notes_nothing_it_does_not_depend_on() {
    assert_eq!(run_reads(FAR_BOX, &[], Band::SURFACE), Reads::default());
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
    assert!(reads.inside > 0.0 || reads.outside > 0.0, "{reads:?}");
}

/// Rounding the corners' values to half floats moves a reading by about this much.
const ROUGH_SLACK: f32 = 0.01;

/// An offset moves the surface outward by what it reads: the look finds it reads that far
/// outside, and nothing inside.
#[test]
fn a_look_finds_how_far_an_offset_reads() {
    let reads = look_reads(OFFSET, &[("amount", 0.3)]);
    assert!((reads.outside - 0.3).abs() < ROUGH_SLACK, "{reads:?}");
    assert!(reads.inside < ROUGH_SLACK, "{reads:?}");
}

/// A shell's walls lie its thickness inside and outside its input's surface: the look finds
/// it reads that far each way.
#[test]
fn a_look_finds_how_far_a_shell_reads() {
    let reads = look_reads(
        "override thickness: f32;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return abs(d) - thickness; }",
        &[("thickness", 0.1)],
    );
    assert!((reads.inside - 0.1).abs() < ROUGH_SLACK, "{reads:?}");
    assert!((reads.outside - 0.1).abs() < ROUGH_SLACK, "{reads:?}");
}

/// A union with a shape far from the model, and a move, read the model's field only where
/// it is the surface, as far out as their own: neither reads further.
#[test]
fn a_look_finds_a_union_and_a_move_read_no_further() {
    for source in [
        FAR_BOX,
        "import distill::script::sample_sdf;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return sample_sdf(p - vec3<f32>(0.5, 0.0, 0.0)); }",
    ] {
        let reads = look_reads(source, &[]);
        assert!(
            reads.inside < ROUGH_SLACK && reads.outside < ROUGH_SLACK,
            "{source}: {reads:?}"
        );
    }
}

/// Steps run at corners alone on the grid of a run count the bricks the run gives: the
/// mesh's, and each step's to hold a band deeper than the surface's.
#[test]
fn corners_count_the_bricks_a_run_gives() {
    let (device, queue) = gpu();
    let grid = grid();
    let deep = Band::SURFACE.read_by(10.0, 0.0);
    let runner = StepRunner::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let (mesh, chosen) = voxelizer
        .voxelize(&device, &queue, &bvh(), &grid, deep)
        .unwrap_or_else(|e| panic!("{e}"));
    let cells = (grid.resolution / BRICK + 1).element_product();
    let field = |bricks| SparseSdf::new(&device, &grid, bricks).unwrap();
    for source in [
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.1; }",
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - 0.15); }",
    ] {
        let (run, look) = (field(cells), field(0));
        let run_step = step(ScriptStep::new, &device, &runner, source, &[]);
        let look_step = step(LookStep::new, &device, &runner, source, &[]);
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut tally = BrickTally::new(&device, 3);
        let corners = voxelizer.voxelize_corners(&device, &mut encoder, &bvh(), &grid, deep);
        tally.record(&mut encoder, &corners);
        let output = look.banded(deep);
        let work = runner.corners_work(&device, &look_step, &corners, output, 0.0);
        record(&device, &mut encoder, &work);
        tally.record(&mut encoder, &look);
        let work = runner.work(&device, &run_step, mesh.banded(deep), run.banded(deep));
        record(&device, &mut encoder, &work);
        tally.record(&mut encoder, &run);
        let counts = tally.finish();
        queue.submit([encoder.finish()]);
        counts.start();
        let counts = counts.wait(&device).unwrap();
        let [corners, look, run] = [0, 1, 2].map(|field| counts[field].bricks);
        assert_eq!(corners, chosen, "{source}");
        assert!(run > 0 && look == run, "{look} against {run}: {source}");
    }
}

//! Tests finding how far from its input's surface a step reads values that matter. A run records
//! this where its input did not hold what it read. A rough look finds it before the run, using
//! only the corners of the cells.

use distill_core::{Aabb, BRICK, Bvh, SdfGrid};
use distill_gpu::{
    Band, BrickTally, LookStep, Reads, Script, ScriptStep, ScriptValues, SparseSdf, StepRunner,
    Voxelizer, interpolation_error,
};
use glam::{Quat, Vec3};

use super::{gpu, record, voxelize::cube};

/// Half the length of the cube's side. The cube is centred on the origin and tilted, so that no
/// face lies along the grid.
const HALF: f32 = 0.75;

fn bvh() -> Bvh {
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    Bvh::build(&cube(Vec3::ZERO, HALF, tilt), 4).unwrap()
}

/// The grid for the runs. It holds the cube and has room for a distant shape. Its voxels are
/// about 0.027 wide.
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

/// How far `source`, with `values`, reads values that matter in a single run. Its input is the
/// cube, voxelized to hold `input_band`, and its output holds the surface's band.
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

/// How far a rough look says that `source`, with `values`, reads values that matter. It looks at
/// the cube over a grid with cells about 0.094 wide, on behalf of a run whose voxels are a tenth
/// of that.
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

/// A shell's inner wall is 24 voxels deep, past the band that the cube holds. The run records
/// that it read that far inside, give or take the band, and nothing outside. If the cube holds
/// values that deep, the run finds nothing missing.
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

/// A blur averages so many values that no single one matters much. The run still records how far
/// it read in both directions. If the input holds values as far as the blur reaches, the run
/// finds nothing missing.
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

/// Where the surface is that of a box far from the cube, the step reads the cube's field far
/// outside its bricks. The result does not depend on it there, so the run records nothing.
#[test]
fn a_run_notes_nothing_it_does_not_depend_on() {
    assert_eq!(run_reads(FAR_BOX, &[], Band::SURFACE), Reads::default());
}

/// This step reads the difference between two values that are 20 voxels apart, both outside the
/// cube's bricks. If both are moved up or down together, the changes cancel out. Only moving
/// them separately shows that they matter.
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

/// About how much a measured distance can change because the corners' values are rounded to half
/// floats.
const ROUGH_SLACK: f32 = 0.01;

/// An offset moves the surface outward. The rough look finds that it reads as far outside as it
/// moves the surface, and nothing inside.
#[test]
fn a_look_finds_how_far_an_offset_reads() {
    let reads = look_reads(OFFSET, &[("amount", 0.3)]);
    assert!((reads.outside - 0.3).abs() < ROUGH_SLACK, "{reads:?}");
    assert!(reads.inside < ROUGH_SLACK, "{reads:?}");
}

/// This shell's walls lie its thickness inside and outside its input's surface. The rough look
/// finds that it reads that far in both directions.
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

/// A union with a distant shape and a move both read the model's field only where it forms the
/// surface, and only as far out as their own band. The rough look finds that neither reads
/// further.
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

/// When steps run only at the corners of a run's grid, they count the bricks that the run would
/// give out. This includes the mesh's bricks, and those of each step whose band is deeper than
/// the surface's.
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

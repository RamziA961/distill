//! What a step reads of its input decides the bricks before it: a step reading where its
//! input holds no brick says so, the steps before give bricks there, and the voxelized
//! mesh is extended with them, until every brick was computed from bricks. A step whose
//! surface reaches into a cell its corners proved far gives that cell a brick.

use std::sync::Arc;

use distill_core::{Aabb, BRICK, Bvh, Field, SdfGrid, SparseField, sparse::BAND_VOXELS};
use distill_gpu::{
    BrickTally, Demand, Script, ScriptStep, SparseSdf, StepCount, StepRunner, Voxelizer,
    read_sparse,
};
use glam::{Quat, UVec3, Vec3};

use super::{gpu, voxelize::cube, voxels};

/// Steps from `source`, each reading what the one before wrote, with the demand on the
/// source and on each step's output, as an app keeps them between runs.
struct Pipeline {
    runner: StepRunner,
    steps: Vec<ScriptStep>,
    outputs: Vec<SparseSdf>,
    demand: Vec<Demand>,
}

impl Pipeline {
    fn new(device: &wgpu::Device, grid: &SdfGrid, scripts: &[(&str, &[(&str, f64)])]) -> Self {
        let runner = StepRunner::new(device).unwrap_or_else(|e| panic!("{e}"));
        let steps = scripts
            .iter()
            .map(|(source, values)| {
                let script = Script::compile(source).unwrap_or_else(|e| panic!("{e}"));
                ScriptStep::new(device, &runner, &script, values).unwrap_or_else(|e| panic!("{e}"))
            })
            .collect();
        let cells = (grid.resolution / BRICK + 1).element_product();
        Self {
            outputs: scripts
                .iter()
                .map(|_| SparseSdf::new(device, grid, cells).unwrap())
                .collect(),
            demand: (0..=scripts.len())
                .map(|_| Demand::new(device, grid))
                .collect(),
            runner,
            steps,
        }
    }

    /// Runs every step from `source` as run `generation`, giving what each found.
    fn run(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        source: &SparseSdf,
        generation: u32,
    ) -> Vec<StepCount> {
        let mut encoder = device.create_command_encoder(&Default::default());
        for demand in &self.demand {
            demand.stamp(device, &mut encoder, generation);
        }
        let mut tally = BrickTally::new(device, self.steps.len() as u32);
        for (i, step) in self.steps.iter().enumerate() {
            let input = if i == 0 { source } else { &self.outputs[i - 1] };
            self.runner.run(
                device,
                &mut encoder,
                step,
                input,
                &self.outputs[i],
                &self.demand[i + 1],
                &self.demand[i],
            );
            tally.record(&mut encoder, &self.outputs[i]);
        }
        let counts = tally.finish();
        queue.submit([encoder.finish()]);
        counts.start();
        counts.wait(device).unwrap()
    }
}

/// Extends `source`, voxelized from `bvh` with `bricks` bricks, with the cells `demand`
/// marks: what an app does once a run's first step read it where it has no brick.
fn extend(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bvh: &Bvh,
    source: Arc<SparseSdf>,
    bricks: u32,
    demand: &Demand,
) -> (SparseSdf, u32) {
    let voxelizer = Voxelizer::new(device).unwrap_or_else(|e| panic!("{e}"));
    let mut extension = voxelizer.prepare_extension(device, bvh, source, bricks, demand);
    let mut encoder = device.create_command_encoder(&Default::default());
    let count = voxelizer.record_extend(&mut encoder, &extension);
    queue.submit([encoder.finish()]);
    count.start();
    let count = count.wait(device).unwrap();
    voxelizer.give_pool(device, &mut extension, count).unwrap();
    let mut encoder = device.create_command_encoder(&Default::default());
    voxelizer.record_copy_base(device, &mut encoder, &extension);
    let first = extension.first_new_brick();
    voxelizer.record_bricks(device, &mut encoder, &extension, first..count, None);
    queue.submit([encoder.finish()]);
    (extension.into_field(), count)
}

/// A shell's inner wall, 24 voxels in, lies where the voxelized cube holds no brick: the
/// first run reads it off the cube's corners and says so. Once the cells it read are given
/// bricks, through a step that passes the cube through and the voxelized cube itself,
/// every value is computed from bricks, and the wall is where the exact distance puts it,
/// as a dense field would.
#[test]
fn a_shell_deeper_than_the_band_is_exact_once_its_reads_have_bricks() {
    let (device, queue) = gpu();
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    let (half, centre) = (0.75, Vec3::ZERO);
    let bvh = Bvh::build(&cube(centre, half, tilt), 4).unwrap();
    let grid = SdfGrid::fit(&bvh.bounds(), 96, 4).unwrap();
    let thickness = 24.0 * grid.voxel_size;
    let pipeline = Pipeline::new(
        &device,
        &grid,
        &[
            ("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }", &[]),
            (
                "override thickness: f32;
                 fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - thickness); }",
                &[("thickness", f64::from(thickness))],
            ),
        ],
    );
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let (field, bricks) = voxelizer
        .voxelize(&device, &queue, &bvh, &grid)
        .unwrap_or_else(|e| panic!("{e}"));
    let (mut source, mut bricks) = (Arc::new(field), bricks);

    let first = pipeline.run(&device, &queue, &source, 1);
    assert!(
        first[1].flags.missed() && !first[1].flags.is_exact(),
        "the shell's wall is read off the corners of the step before at first: {first:?}"
    );
    let mut generation = 1;
    let counts = loop {
        generation += 1;
        assert!(generation < 6, "no exact field after {generation} runs");
        let counts = pipeline.run(&device, &queue, &source, generation);
        if counts[0].flags.missed() {
            let (extended, count) =
                extend(&device, &queue, &bvh, source, bricks, &pipeline.demand[0]);
            assert!(count > bricks, "{count} bricks, {bricks} before");
            (source, bricks) = (Arc::new(extended), count);
        } else if counts.iter().all(|count| count.flags.is_exact()) {
            break counts;
        }
    };
    assert!(
        counts.iter().all(|count| count.flags.is_whole()),
        "{counts:?}"
    );

    let read = read_sparse(&device, &queue, &pipeline.outputs[1]).unwrap();
    let field = Field::sparse(&read);
    let band = BAND_VOXELS * grid.voxel_size;
    let mut inner = 0;
    for voxel in voxels(&grid) {
        let p = grid.voxel_center(voxel);
        let local = tilt.inverse() * (p - centre);
        let distance = bvh.closest_distance(p);
        let d = if (local.abs() - half).max_element() < 0.0 {
            -distance
        } else {
            distance
        };
        let expected = d.max(-d - thickness);
        if expected.abs() > band {
            continue;
        }
        inner += usize::from(d < -thickness / 2.0);
        let value = field.at(voxel);
        // Half floats, in voxels, at up to about the thickness from the surface.
        let rounding = 2.0 * (thickness + band) / 2048.0;
        assert!(
            (value - expected).abs() <= rounding + 1e-5,
            "voxel {voxel} at {p}: {value}, expected {expected}"
        );
    }
    assert!(inner > 100, "only {inner} voxels about the inner wall");
}

/// A thin column rising from a sphere, too thin for any cell's corners to see, reaches
/// cells the corners prove far. The bricks below it show its solid crossing into them, so
/// they are given bricks: in rounds within the run, then, where it leaks further than they
/// reach, by the next run, from the cells the last round marked. Its top is then where the
/// script puts it.
#[test]
fn a_surface_the_corners_miss_gets_bricks_where_it_leaks() {
    let (device, queue) = gpu();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 96, 4).unwrap();
    // A small sphere low in the grid, with room above it for the column.
    let (centre, radius) = (Vec3::new(0.0, -0.5, 0.0), 0.4);
    let dense: Vec<f32> = voxels(&grid)
        .map(|v| (grid.voxel_center(v) - centre).length() - radius)
        .collect();
    let input = SparseField::from_dense(&Field::new(grid, &dense).unwrap());
    let source = SparseSdf::upload(&device, &queue, &input).unwrap();
    // On the middle voxel of a cell across, so no corner is in the column.
    let first = grid.voxel_center(UVec3::ZERO);
    let axis_voxel =
        ((centre - first) / grid.voxel_size).round().as_uvec3() / BRICK * BRICK + BRICK / 2;
    let axis = grid.voxel_center(axis_voxel);
    // Past where the corners can see it: they prove cells far only about 19 voxels from
    // the sphere, at the most a cell's corner can be from its window.
    let height = 30.0 * grid.voxel_size;
    let pipeline = Pipeline::new(
        &device,
        &grid,
        &[(
            "override x: f32; override y: f32; override z: f32; override width: f32;
             override height: f32;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 let column = length(p.xz - vec2<f32>(x, z)) < width && p.y > y;
                 return select(d, d - height, column);
             }",
            &[
                ("x", f64::from(axis.x)),
                ("y", f64::from(centre.y)),
                ("z", f64::from(axis.z)),
                ("width", f64::from(1.5 * grid.voxel_size)),
                ("height", f64::from(height)),
            ],
        )],
    );
    let first = pipeline.run(&device, &queue, &source, 1);
    assert!(
        first[0].flags.leaked() && !first[0].flags.is_whole(),
        "{first:?}"
    );
    let second = pipeline.run(&device, &queue, &source, 2);
    assert!(
        !second[0].flags.leaked() && second[0].flags.is_whole(),
        "{second:?}"
    );
    assert!(
        second[0].bricks > first[0].bricks,
        "{first:?} then {second:?}"
    );
    let read = read_sparse(&device, &queue, &pipeline.outputs[0]).unwrap();
    let field = Field::sparse(&read);
    // Inside the column a few voxels below its top, and outside it a few voxels above.
    let top = centre.y + radius + height;
    assert!(
        top + 8.0 * grid.voxel_size < grid.bounds().max.y,
        "the column leaves the grid"
    );
    let below = Vec3::new(axis.x, top - 4.0 * grid.voxel_size, axis.z);
    let above = Vec3::new(axis.x, top + 4.0 * grid.voxel_size, axis.z);
    assert!(
        field.sample(below) < 0.0,
        "below the top: {}",
        field.sample(below)
    );
    assert!(
        field.sample(above) > 0.0,
        "above the top: {}",
        field.sample(above)
    );
}

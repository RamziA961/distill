//! How far from its surface a field holds its values in bricks. This is as far as the next step
//! reads, so a step whose surface lies deep inside its input's reads exact values and needs only
//! one run. If a step's surface reaches into a cell that its corners proved to be far away, the
//! cell gets a brick within the same run.

use distill_core::{Aabb, BRICK, Bvh, Field, SdfGrid, SparseField, sparse::BAND_VOXELS};
use distill_gpu::{
    Band, BrickTally, Script, ScriptStep, SparseSdf, StepCount, StepRunner, Voxelizer, read_sparse,
};
use glam::{Quat, UVec3, Vec3};

use super::{gpu, record, voxelize::cube, voxels};

/// A step's script, its values, and the band that its output holds.
type PipelineStep<'a> = (&'a str, &'a [(&'a str, f64)], Band);

/// Steps that start from a source field. Each reads what the one before it wrote, and has its
/// own band for its output.
struct Pipeline {
    runner: StepRunner,
    steps: Vec<(ScriptStep, Band)>,
    outputs: Vec<SparseSdf>,
}

impl Pipeline {
    fn new(device: &wgpu::Device, grid: &SdfGrid, scripts: &[PipelineStep]) -> Self {
        let runner = StepRunner::new(device).unwrap_or_else(|e| panic!("{e}"));
        let steps = scripts
            .iter()
            .map(|(source, values, band)| {
                let script = Script::compile(source).unwrap_or_else(|e| panic!("{e}"));
                let step = script
                    .values(values)
                    .and_then(|values| {
                        ScriptStep::new(device, &runner, &script, values).unless_refused()
                    })
                    .unwrap_or_else(|e| panic!("{e}"));
                (step, *band)
            })
            .collect();
        let cells = (grid.resolution / BRICK + 1).element_product();
        Self {
            outputs: scripts
                .iter()
                .map(|_| SparseSdf::new(device, grid, cells).unwrap())
                .collect(),
            runner,
            steps,
        }
    }

    /// Runs every step, starting from `source`, which holds `source_band`. Returns what each
    /// step found.
    fn run(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        source: &SparseSdf,
        source_band: Band,
    ) -> Vec<StepCount> {
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut tally = BrickTally::new(device, self.steps.len() as u32);
        for (i, (step, band)) in self.steps.iter().enumerate() {
            let (input, input_band) = if i == 0 {
                (source, source_band)
            } else {
                (&self.outputs[i - 1], self.steps[i - 1].1)
            };
            record(
                device,
                &mut encoder,
                &self.runner.work(
                    device,
                    step,
                    input.banded(input_band),
                    self.outputs[i].banded(*band),
                ),
            );
            tally.record(&mut encoder, &self.outputs[i]);
        }
        let counts = tally.finish();
        queue.submit([encoder.finish()]);
        counts.start();
        counts.wait(device).unwrap()
    }
}

/// A shell's inner wall is 24 voxels deep, far past the usual band around the voxelized cube's
/// surface. Here, the cube and the step after it, which passes the cube through, both hold
/// bricks as deep as the shell reads. A single run then puts the wall exactly where the true
/// distance does, as a dense field would.
#[test]
fn a_shell_as_deep_as_its_band_is_exact_in_one_run() {
    let (device, queue) = gpu();
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    let (half, centre) = (0.75, Vec3::ZERO);
    let bvh = Bvh::build(&cube(centre, half, tilt), 4).unwrap();
    let grid = SdfGrid::fit(&bvh.bounds(), 96, 4).unwrap();
    let depth = 24.0;
    let thickness = depth * grid.voxel_size;
    // The shell's output holds the surface's band. The step before it holds values as deep as
    // the shell reads. The cube holds values as deep as that step reads, which is no deeper.
    let shell = Band::SURFACE;
    let passed = shell.read_by(depth, 0.0);
    let mesh = passed.read_by(0.0, 0.0);
    let pipeline = Pipeline::new(
        &device,
        &grid,
        &[
            (
                "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }",
                &[],
                passed,
            ),
            (
                "override thickness: f32;
                 fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - thickness); }",
                &[("thickness", f64::from(thickness))],
                shell,
            ),
        ],
    );
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let (source, _) = voxelizer
        .voxelize(&device, &queue, &bvh, &grid, mesh)
        .unwrap_or_else(|e| panic!("{e}"));
    let counts = pipeline.run(&device, &queue, &source, mesh);
    assert!(
        counts
            .iter()
            .all(|count| count.flags.is_whole() && !count.flags.leaked()),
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
        // Values are stored as half floats, in voxels, up to about the thickness from the
        // surface.
        let rounding = 2.0 * (thickness + band) / 2048.0;
        assert!(
            (value - expected).abs() <= rounding + 1e-5,
            "voxel {voxel} at {p}: {value}, expected {expected}"
        );
    }
    assert!(inner > 100, "only {inner} voxels about the inner wall");
}

/// The same shell, but its input only holds the usual band around its surface. The wall is then
/// read from the corners of the cube's cells, and is wrong by a voxel or more. This shows why
/// the input has to hold more.
#[test]
fn a_shell_deeper_than_its_band_is_read_off_corners() {
    let (device, queue) = gpu();
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    let (half, centre) = (0.75, Vec3::ZERO);
    let bvh = Bvh::build(&cube(centre, half, tilt), 4).unwrap();
    let grid = SdfGrid::fit(&bvh.bounds(), 96, 4).unwrap();
    let thickness = 24.0 * grid.voxel_size;
    let pipeline = Pipeline::new(
        &device,
        &grid,
        &[(
            "override thickness: f32;
             fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - thickness); }",
            &[("thickness", f64::from(thickness))],
            Band::SURFACE,
        )],
    );
    let voxelizer = Voxelizer::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let (source, _) = voxelizer
        .voxelize(&device, &queue, &bvh, &grid, Band::SURFACE)
        .unwrap_or_else(|e| panic!("{e}"));
    pipeline.run(&device, &queue, &source, Band::SURFACE);
    let read = read_sparse(&device, &queue, &pipeline.outputs[0]).unwrap();
    let field = Field::sparse(&read);
    let worst = voxels(&grid)
        .filter_map(|voxel| {
            let p = grid.voxel_center(voxel);
            let local = tilt.inverse() * (p - centre);
            let inside = (local.abs() - half).max_element() < 0.0;
            let distance = bvh.closest_distance(p);
            let d = if inside { -distance } else { distance };
            // Look at the area around the inner wall.
            let expected = d.max(-d - thickness);
            (d < -thickness / 2.0 && expected.abs() < grid.voxel_size)
                .then(|| (field.at(voxel) - expected).abs())
        })
        .fold(0.0, f32::max);
    assert!(
        worst > 0.5 * grid.voxel_size,
        "the wall read off corners is within {worst} of exact"
    );
}

/// A thin column rises from a sphere. It is too thin for the corners of any cell to see, and it
/// reaches cells that the corners prove to be far away. The bricks below show the solid crossing
/// into those cells, so they are given bricks too, round by round within the run, until nothing
/// leaks any more. The column's top is then where the script puts it.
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
    // The column stands on the middle voxel of a cell, so that no corner is inside it.
    let first = grid.voxel_center(UVec3::ZERO);
    let axis_voxel =
        ((centre - first) / grid.voxel_size).round().as_uvec3() / BRICK * BRICK + BRICK / 2;
    let axis = grid.voxel_center(axis_voxel);
    // This is higher than the corners can see. They prove a cell to be far away only from about
    // 19 voxels above the sphere, which is the furthest that a cell's corner can be from its
    // window.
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
            Band::SURFACE,
        )],
    );
    let counts = pipeline.run(&device, &queue, &source, Band::SURFACE);
    assert!(
        !counts[0].flags.leaked() && counts[0].flags.is_whole(),
        "{counts:?}"
    );
    let read = read_sparse(&device, &queue, &pipeline.outputs[0]).unwrap();
    let field = Field::sparse(&read);
    // Check inside the column, a few voxels below its top, and outside it, a few voxels above.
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

/// If a step moves the solid away, no bricks stay where it was. A field has the bricks of its
/// own surface, not those of every step before it.
#[test]
fn a_surface_moved_away_takes_its_bricks_with_it() {
    let (device, queue) = gpu();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 96, 4).unwrap();
    let (left, right, radius) = (Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.5, 0.0, 0.0), 0.3);
    let dense: Vec<f32> = voxels(&grid)
        .map(|v| (grid.voxel_center(v) - left).length() - radius)
        .collect();
    let input = SparseField::from_dense(&Field::new(grid, &dense).unwrap());
    let source = SparseSdf::upload(&device, &queue, &input).unwrap();
    // A sphere at `x`, whatever the input was.
    let sphere = "override x: f32; override radius: f32;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p - vec3<f32>(x, 0.0, 0.0)) - radius; }";
    let at = |centre: Vec3| [("x", f64::from(centre.x)), ("radius", f64::from(radius))];
    let (on_left, on_right) = (at(left), at(right));
    let pipeline = Pipeline::new(
        &device,
        &grid,
        &[
            (sphere, &on_left, Band::SURFACE),
            (sphere, &on_right, Band::SURFACE),
        ],
    );
    let counts = pipeline.run(&device, &queue, &source, Band::SURFACE);
    assert!(counts.iter().all(|c| c.flags.is_whole()), "{counts:?}");
    // This is the same sphere, moved. It needs about as many bricks as before, depending on how
    // it lies among the cells.
    let (before, after) = (counts[0].bricks, counts[1].bricks);
    assert!(
        f64::from(after) < 1.2 * f64::from(before),
        "{after} bricks after moving, {before} before"
    );
    let read = read_sparse(&device, &queue, &pipeline.outputs[1]).unwrap();
    let field = Field::sparse(&read);
    assert!(field.sample(right) < 0.0 && field.sample(left) > 0.0);
}

/// A speck of solid in a cell whose corners all lie far outside. A step that is steeper than its
/// corners show can leave this behind. The cell has a brick that the corners cannot explain, so
/// the brick must hold detail too fine for them to see. A later step keeps the brick, even if it
/// changes every corner.
#[test]
fn detail_finer_than_corners_is_carried_through_a_step() {
    let (device, queue) = gpu();
    let grid = SdfGrid::fit(&Aabb::new(Vec3::ZERO, Vec3::ONE), 32, 0).unwrap();
    let h = grid.voxel_size;
    let cells = grid.resolution / BRICK;
    let corners = cells + 1;
    let far = 30.0 * h;
    let coarse = vec![far; corners.element_product() as usize];
    // A single brick, in the cell at (1, 1, 1), with a speck in the middle.
    let speck = UVec3::ONE;
    let mut table = vec![u32::MAX; cells.element_product() as usize];
    table[(speck.x + speck.y * cells.x + speck.z * cells.x * cells.y) as usize] = 0;
    let side = BRICK + 1;
    let middle = Vec3::splat(BRICK as f32 / 2.0);
    let bricks = (0..side.pow(3))
        .map(|i| {
            let at = UVec3::new(i % side, i / side % side, i / (side * side)).as_vec3();
            // This is steeper than a distance. It is far away, as the corners say, except at the
            // speck.
            let distance = at.distance(middle) - 1.5;
            if distance < 1.0 { distance * h } else { far }
        })
        .collect();
    let input = SparseField::from_parts(grid, coarse, table, bricks).unwrap();
    let source = SparseSdf::upload(&device, &queue, &input).unwrap();
    let centre = grid.voxel_center(speck * BRICK + BRICK / 2);
    assert!(Field::sparse(&input).sample(centre) < 0.0);

    let pipeline = Pipeline::new(
        &device,
        &grid,
        &[(
            "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.001; }",
            &[],
            Band::SURFACE,
        )],
    );
    pipeline.run(&device, &queue, &source, Band::SURFACE);
    let read = read_sparse(&device, &queue, &pipeline.outputs[0]).unwrap();
    eprintln!(
        "DEBUG bricks={} table={:?}",
        read.brick_count(),
        read.table().iter().filter(|&&s| s != u32::MAX).count()
    );
    let value = Field::sparse(&read).sample(centre);
    assert!(value < 0.0, "the speck is gone: {value}");
}

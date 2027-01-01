//! The built-in step that makes a field's values real distances again.

use distill_core::SdfGrid;
use distill_script::shaders::ShaderError;

use crate::{
    Banded, SparseSdf, StepRunner,
    compiling::compile,
    shaders, sparse,
    step::{BrickWriter, Writer},
    step_scratch,
    step_work::{Dispatch, Over, StepWork},
    wgpu_helpers::{
        buffer, buffer_group, group_layout, pipeline, pipeline_layout, read, read_write, shader,
        uniform, uniform_buffer,
    },
};

/// Must match `@workgroup_size` of `seed`, `gather` and `spread` in `true_distances.wesl`, and
/// `CORNERS_SIZE` there.
const WORKGROUP_SIZE: u32 = 4;

/// The work of measuring a brick again, as a multiple of what a light script does. It was timed
/// as 8 on a large GPU and 15 on a small one.
const BRICK_ITEMS: u32 = 16;

/// The work of finding a brick's points of the surface, as a multiple of what a light script
/// does.
const FIND_ITEMS: u32 = 2;

/// The label of the buffers and bind groups that hold points.
const POINTS: &str = "distill surface points";

/// A built-in step that makes a field's values real distances again.
///
/// A script that twists, bends, stretches or displaces a model puts its surface in the right
/// place, but the values around it are then no longer the distance to it. This matters to the
/// steps that follow. To hollow a model with a wall of 2 mm, a step looks for the places where
/// the field says 2 mm. If the values are off, the wall comes out uneven. This step keeps the
/// surface where it is, and measures the values around it again.
///
/// Users add it to their pipeline where it helps. It never runs by itself, because it takes
/// several times as long as a script and softens sharp edges slightly. [`RemoveCrumbs`] also uses
/// some of its passes.
///
/// Build it once with [`Self::new`]. For each run, [`Self::work`] plans what the GPU has to do.
///
/// # Limits
///
/// It cannot see past the grid. The grid usually has room for the whole shape, but not for one
/// without an end, such as a tilted ground plane. Distances near the edge of the grid can then be
/// too large.
///
/// # How it works
///
/// A script only sees one point at a time, and this has to find the nearest point of the whole
/// surface. That is why it is not a script. See [`shaders::true_distances`] for how it does so.
///
/// [`RemoveCrumbs`]: crate::RemoveCrumbs
pub struct TrueDistances {
    seed: wgpu::ComputePipeline,
    find: wgpu::ComputePipeline,
    gather: wgpu::ComputePipeline,
    spread: wgpu::ComputePipeline,
    corners: wgpu::ComputePipeline,
    bricks: wgpu::ComputePipeline,
    rough: wgpu::ComputePipeline,
    /// The layout of the group with the input.
    read_layout: wgpu::BindGroupLayout,
    /// The layout of the group for the passes that find and spread points.
    prepare_layout: wgpu::BindGroupLayout,
    /// The layout of the group with the point that each corner knows, which the passes that
    /// write the output read.
    known_layout: wgpu::BindGroupLayout,
}

impl TrueDistances {
    /// Builds the step to run on `runner`.
    pub async fn new(device: &wgpu::Device, runner: &StepRunner) -> Result<Self, ShaderError> {
        const LABEL: &str = "distill true distances";
        let shader = shader(device, LABEL, shaders::compile(shaders::TRUE_DISTANCES)?);
        let prepare_layout = group_layout(
            device,
            LABEL,
            &[
                read(0),
                read_write(1),
                read_write(2),
                uniform(3),
                read(4),
                read(5),
            ],
        );
        let known_layout = group_layout(device, LABEL, &[read(0)]);
        let read_layout = SparseSdf::read_layout(device);
        let prepare = pipeline_layout(
            device,
            LABEL,
            &[Some(&read_layout), None, Some(&prepare_layout)],
        );
        let write = runner.writer_layout(device, &known_layout);
        let pipeline = |entry_point, layout| pipeline(device, layout, &shader, entry_point, &[]);
        let [seed, find, gather, spread, corners, bricks, rough] = compile(device, || {
            [
                pipeline("seed", &prepare),
                pipeline("find", &prepare),
                pipeline("gather", &prepare),
                pipeline("spread", &prepare),
                pipeline("corners", &write),
                pipeline("bricks", &write),
                pipeline("rough", &write),
            ]
        })
        .await;
        Ok(Self {
            seed,
            find,
            gather,
            spread,
            corners,
            bricks,
            rough,
            read_layout,
            prepare_layout,
            known_layout,
        })
    }

    /// Plans a run that measures the distances of `input` again, and writes them into `output`.
    /// Both fields must be on the same grid. Record the result as you would that of
    /// [`StepRunner::work`].
    ///
    /// `input` only needs to hold [`Band::SURFACE`](crate::Band::SURFACE), however wide the band
    /// of `output` is, because this step only reads it at its surface.
    pub fn work(
        &self,
        device: &wgpu::Device,
        runner: &StepRunner,
        input: Banded,
        output: Banded,
    ) -> StepWork {
        let over = || over_corners(input.field.grid());
        let mut first: Vec<_> = Over::batches(input.field.capacity(), FIND_ITEMS)
            .map(|(first_brick, over)| {
                let pass = Pass {
                    first_brick,
                    ..Pass::default()
                };
                (&self.find, pass, over)
            })
            .collect();
        first.push((&self.gather, Pass::default(), over()));
        let (prepare, known) = self.prepare(device, input.field, first);
        let writer = Writer {
            corners: &self.corners,
            values: None,
            // How far this step reads need not be checked, because it only reads its input at
            // the surface.
            nudge: 0.0,
            prepare,
            own: Some(known),
        };
        let bricks = BrickWriter {
            pipeline: &self.bricks,
            items: BRICK_ITEMS,
        };
        runner.write(device, writer, bricks, input, output)
    }

    /// Plans a rough version of [`Self::work`], for a rough look at a pipeline. A rough look
    /// comes before a run, and finds out how large the grid has to be. This is what
    /// [`StepRunner::corners_work`] does for a script. `input` and `output` hold only the corners
    /// of their cells.
    pub fn corners_work(
        &self,
        device: &wgpu::Device,
        runner: &StepRunner,
        input: &SparseSdf,
        output: Banded,
    ) -> StepWork {
        let first = vec![(&self.seed, Pass::default(), over_corners(input.grid()))];
        let (prepare, known) = self.prepare(device, input, first);
        let writer = Writer {
            corners: &self.rough,
            values: None,
            nudge: 0.0,
            prepare,
            own: Some(known),
        };
        runner.write_corners(device, writer, input, output)
    }

    /// Finds the points of `field`'s surface with the passes in `first`, each with what it runs
    /// over, and then spreads them from corner to corner. Returns the passes, and the bind group
    /// with the point that each corner knows in the end.
    fn prepare(
        &self,
        device: &wgpu::Device,
        field: &SparseSdf,
        first: Vec<(&wgpu::ComputePipeline, Pass, Over)>,
    ) -> (Vec<Dispatch>, wgpu::BindGroup) {
        let bytes = step_scratch::points_bytes(sparse::cells(field.grid()));
        let [one, other] =
            [(); 2].map(|()| buffer(device, POINTS, bytes, wgpu::BufferUsages::STORAGE));
        let found = buffer(
            device,
            "distill surface points found",
            step_scratch::found_bytes(field.capacity().max(1)),
            wgpu::BufferUsages::STORAGE,
        );
        let points = Points {
            found: &found,
            each: [&one, &other],
        };
        let over = || over_corners(field.grid());
        let dispatches = self.spread(device, field, first, &points, &over);
        let known = buffer_group(
            device,
            POINTS,
            &self.known_layout,
            &[(0, points.last(field))],
        );
        (dispatches, known)
    }

    /// Plans the passes that give each corner a nearby point of the surface, starting from the
    /// points already found in the bricks. `over` returns what each pass runs over.
    pub(crate) fn spread_found(
        &self,
        device: &wgpu::Device,
        field: &SparseSdf,
        points: &Points,
        over: &dyn Fn() -> Over,
    ) -> Vec<Dispatch> {
        let first = vec![(&self.gather, Pass::default(), over())];
        self.spread(device, field, first, points, over)
    }

    /// Plans the passes in `first`, which give corners their first points, and then the rounds
    /// that spread points from corner to corner. `over` returns what each round runs over.
    fn spread(
        &self,
        device: &wgpu::Device,
        field: &SparseSdf,
        first: Vec<(&wgpu::ComputePipeline, Pass, Over)>,
        points: &Points,
        over: &dyn Fn() -> Over,
    ) -> Vec<Dispatch> {
        let read = field.read_group(device, &self.read_layout);
        let dispatch = |pipeline: &wgpu::ComputePipeline, pass: Pass, from: usize, over| {
            let pass = uniform_buffer(device, POINTS, &[pass.reach, pass.first_brick, 0, 0]);
            let buffers = [
                (0, points.each[from]),
                (1, points.each[1 - from]),
                (2, points.found),
                (3, &pass),
                (4, field.brick_cells()),
                (5, field.counter()),
            ];
            let group = buffer_group(device, POINTS, &self.prepare_layout, &buffers);
            Dispatch {
                pipeline: pipeline.clone(),
                groups: vec![(0, read.clone()), (2, group)],
                over,
            }
        };
        let mut dispatches: Vec<_> = (first.into_iter())
            .map(|(pipeline, pass, over)| dispatch(pipeline, pass, 1, over))
            .collect();
        let mut from = 0;
        for reach in reaches(field.grid()) {
            let pass = Pass {
                reach,
                ..Pass::default()
            };
            dispatches.push(dispatch(&self.spread, pass, from, over()));
            from = 1 - from;
        }
        dispatches
    }
}

/// A pass over all the corners of `grid`'s cells.
pub(crate) fn over_corners(grid: &SdfGrid) -> Over {
    Over::grid(WORKGROUP_SIZE, sparse::cells(grid) + 1)
}

/// The buffers used to find and spread points of the surface.
pub(crate) struct Points<'a> {
    /// For each brick, the points nearest to the corners of its cell.
    pub(crate) found: &'a wgpu::Buffer,
    /// The point that each corner knows. The first points go into the first buffer. Each round
    /// of spreading then reads one buffer and writes the other.
    pub(crate) each: [&'a wgpu::Buffer; 2],
}

impl<'a> Points<'a> {
    /// The buffer of [`Self::each`] that the last round writes to.
    pub(crate) fn last(&self, field: &SparseSdf) -> &'a wgpu::Buffer {
        self.each[reaches(field.grid()).count() % 2]
    }
}

/// The settings for a pass that finds or spreads points. Each kind of pass uses only some of
/// them. This mirrors `Pass` in `true_distances.wesl`, without its padding.
#[derive(Clone, Copy, Default)]
struct Pass {
    /// How many corners away `spread` looks.
    reach: u32,
    /// The first brick that `find` runs over.
    first_brick: u32,
}

/// How many corners away each round of spreading looks on `grid`. The first round looks one
/// corner away. The next rounds start at half the grid's length, and halve that until it is one
/// again. A last round at one corrects most of the errors that such long jumps leave.
fn reaches(grid: &SdfGrid) -> impl Iterator<Item = u32> {
    let longest = (sparse::cells(grid) + 1).max_element().next_power_of_two();
    let halving = std::iter::successors(Some(longest / 2), |reach| Some(reach / 2))
        .take_while(|reach| *reach > 0);
    std::iter::once(1).chain(halving).chain(std::iter::once(1))
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::shaders::tests::binding_size;

    #[test]
    fn a_point_can_cross_the_whole_grid() {
        let unit = distill_core::Aabb::new(Vec3::ZERO, Vec3::ONE);
        let grid = SdfGrid::fit(&unit, 100, 4).unwrap();
        let cells = sparse::cells(&grid).max_element();
        let reaches: Vec<_> = reaches(&grid).collect();
        assert_eq!((reaches[0], reaches[reaches.len() - 1]), (1, 1));
        assert!(reaches.iter().sum::<u32>() >= cells, "{reaches:?}");
    }

    #[test]
    fn the_points_match_the_buffers_made_for_them() {
        let module = shaders::compile(shaders::TRUE_DISTANCES)
            .unwrap_or_else(|e| panic!("{e}"))
            .module;
        assert_eq!(
            u64::from(binding_size(&module, "known")),
            step_scratch::POINT_BYTES
        );
        assert_eq!(
            u64::from(binding_size(&module, "found")) * 8,
            step_scratch::FOUND_BYTES
        );
    }
}

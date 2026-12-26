//! Measuring a field's distances again from its own surface, for the steps after one that
//! bent, stretched or displaced it. See `true_distances.wesl`.

use distill_core::SdfGrid;

use crate::{
    Banded, SparseSdf, StepRunner,
    shaders::{self, ShaderError},
    sparse,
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

/// How many times a light script's work at a brick measuring again is, as timed on a large
/// and a small GPU: 8 and 15.
const BRICK_ITEMS: u32 = 16;

/// How many times a light script's work at a brick finding the points of the surface in it is.
const FIND_ITEMS: u32 = 2;

/// What the buffers and groups of points are named.
const POINTS: &str = "distill surface points";

/// Makes a field a true distance to its own surface, as a step: the surface stays where it
/// is, and the values about it become how far away it is. It reads its input near the
/// surface alone, whatever its output holds.
pub struct TrueDistances {
    seed: wgpu::ComputePipeline,
    find: wgpu::ComputePipeline,
    gather: wgpu::ComputePipeline,
    spread: wgpu::ComputePipeline,
    corners: wgpu::ComputePipeline,
    bricks: wgpu::ComputePipeline,
    rough: wgpu::ComputePipeline,
    /// What reads the input.
    read_layout: wgpu::BindGroupLayout,
    /// What the passes finding and spreading points bind.
    prepare_layout: wgpu::BindGroupLayout,
    /// The points each corner knows of, which the passes writing the output read.
    known_layout: wgpu::BindGroupLayout,
}

impl TrueDistances {
    /// Builds it to run on `runner`.
    pub fn new(device: &wgpu::Device, runner: &StepRunner) -> Result<Self, ShaderError> {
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
        Ok(Self {
            seed: pipeline("seed", &prepare),
            find: pipeline("find", &prepare),
            gather: pipeline("gather", &prepare),
            spread: pipeline("spread", &prepare),
            corners: pipeline("corners", &write),
            bricks: pipeline("bricks", &write),
            rough: pipeline("rough", &write),
            read_layout,
            prepare_layout,
            known_layout,
        })
    }

    /// The work writing `input`'s distances, measured again, into `output`, two fields on
    /// the same grid, as [`StepRunner::work`] is for a script.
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
            // What it reads is not checked: it reads its input at the surface alone.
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

    /// The work writing `input`'s distances, measured again roughly, into `output`, two
    /// fields held at their cells' corners alone, as [`StepRunner::corners_work`] is for a
    /// script: so a rough look sees the steps after reach as far as they will.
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

    /// What finds the points of `field`'s surface, by the passes of `first`, each going
    /// over so much, then spreads them from corner to corner; and the group holding the
    /// points each corner knows of in the end.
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

    /// The passes giving each corner the nearest of the points found in the bricks of `field`
    /// about it, then spreading them from corner to corner, each going over `over`.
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

    /// The passes of `first`, each going over so much, which give corners their first points,
    /// then those spreading them from corner to corner, each going over `over`.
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

/// Every corner of `grid`'s cells, for a pass finding or spreading points.
pub(crate) fn over_corners(grid: &SdfGrid) -> Over {
    Over::grid(WORKGROUP_SIZE, sparse::cells(grid) + 1)
}

/// Where points of a surface are held as they are found and spread.
pub(crate) struct Points<'a> {
    /// The nearest of each brick to its cell's corners.
    pub(crate) found: &'a wgpu::Buffer,
    /// What each corner knows of: a round reads what the one before wrote, and writes the
    /// other. The first are written to the first.
    pub(crate) each: [&'a wgpu::Buffer; 2],
}

impl<'a> Points<'a> {
    /// The one of [`Self::each`] holding what the corners of `field`'s cells know of in the end.
    pub(crate) fn last(&self, field: &SparseSdf) -> &'a wgpu::Buffer {
        self.each[reaches(field.grid()).count() % 2]
    }
}

/// What a pass finding or spreading points goes by, each what it needs. Mirrors `Pass` in
/// `true_distances.wesl`, but for its padding.
#[derive(Clone, Copy, Default)]
struct Pass {
    /// How many corners away `spread` looks.
    reach: u32,
    /// The first brick `find` goes over.
    first_brick: u32,
}

/// How many corners away each round of spreading looks on `grid`: one, then halving from
/// half the grid's length down to one, and one again, which mends most of what jumping so
/// far misses.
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

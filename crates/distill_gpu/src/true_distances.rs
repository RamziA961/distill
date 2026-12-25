//! Measuring a field's distances again from its own surface, for the steps after one that
//! bent, stretched or displaced it. See `true_distances.wesl`.

use distill_core::SdfGrid;
use glam::UVec3;

use crate::{
    Banded, SparseSdf, StepRunner,
    shaders::{self, ShaderError},
    sparse,
    step::Writer,
    step_work::{Dispatch, Over, StepWork},
    wgpu_helpers::{
        buffer, buffer_group, group_layout, pipeline, pipeline_layout, read, read_write, shader,
        uniform, uniform_buffer,
    },
};

/// Must match `@workgroup_size` of `seed`, `gather` and `spread` in `true_distances.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// Must match `@workgroup_size` of `find` in `true_distances.wesl`.
const FIND_WORKGROUP_SIZE: u32 = 64;

/// Bytes of a `SurfacePoint` in `true_distances.wesl`.
pub(crate) const POINT_BYTES: u64 = 8;

/// Bytes of the points found in each brick: one packed in a word for each of its cell's
/// corners.
pub(crate) const FOUND_BYTES: u64 = 8 * 4;

/// How many times a light script's work at a brick measuring again is, as timed on a large
/// and a small GPU: 8 and 15.
const BRICK_ITEMS: u32 = 16;

/// The bricks one dispatch finds the points of the surface in, and how many times a light
/// script's work at a brick that is.
const FIND_BRICKS: u32 = 2048;
const FIND_ITEMS: u32 = 2;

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
            prepare_layout,
            known_layout,
        })
    }

    /// Records measuring `input`'s distances again into `output`, all at once: see
    /// [`Self::work`].
    pub fn run(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        runner: &StepRunner,
        input: Banded,
        output: Banded,
    ) {
        self.work(device, runner, input, output)
            .record(device, encoder);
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
        let cells = sparse::cells(input.field.grid());
        let bricks = input.field.capacity();
        let mut first: Vec<_> = (0..bricks)
            .step_by(FIND_BRICKS as usize)
            .map(|slot| {
                let bricks = FIND_BRICKS.min(bricks - slot);
                let groups = UVec3::new(bricks.div_ceil(FIND_WORKGROUP_SIZE), 1, 1);
                let over = Over::Workgroups(groups, bricks * FIND_ITEMS);
                (&self.find, slot, over)
            })
            .collect();
        first.push((&self.gather, 0, Over::grid(WORKGROUP_SIZE, cells + 1)));
        let (prepare, known) = self.prepare(device, input.field, first);
        let writer = Writer {
            corners: &self.corners,
            values: vec![0; 4],
            // What it reads is not checked: it reads its input at the surface alone.
            nudge: 0.0,
            brick_items: BRICK_ITEMS,
            prepare,
            own: Some(known),
        };
        runner.write(device, writer, &self.bricks, input, output)
    }

    /// Records measuring distances again roughly, all at once: see [`Self::corners_work`].
    pub fn run_corners(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        runner: &StepRunner,
        input: &SparseSdf,
        output: &SparseSdf,
    ) {
        self.corners_work(device, runner, input, output)
            .record(device, encoder);
    }

    /// The work writing `input`'s distances, measured again roughly, into `output`, two
    /// fields held at their cells' corners alone, as [`StepRunner::corners_work`] is for a
    /// script: so a rough look sees the steps after reach as far as they will.
    pub fn corners_work(
        &self,
        device: &wgpu::Device,
        runner: &StepRunner,
        input: &SparseSdf,
        output: &SparseSdf,
    ) -> StepWork {
        let corners = sparse::cells(input.grid()) + 1;
        let first = vec![(&self.seed, 0, Over::grid(WORKGROUP_SIZE, corners))];
        let (prepare, known) = self.prepare(device, input, first);
        let writer = Writer {
            corners: &self.rough,
            values: vec![0; 4],
            nudge: 0.0,
            brick_items: BRICK_ITEMS,
            prepare,
            own: Some(known),
        };
        runner.write_corners(device, writer, input, output)
    }

    /// What finds the points of `field`'s surface, by the passes of `first`, each told a
    /// number and going over so much, then spreads them from corner to corner; and the
    /// group holding the points each corner knows of in the end.
    fn prepare(
        &self,
        device: &wgpu::Device,
        field: &SparseSdf,
        first: Vec<(&wgpu::ComputePipeline, u32, Over)>,
    ) -> (Vec<Dispatch>, wgpu::BindGroup) {
        const LABEL: &str = "distill surface points";
        let corners = sparse::cells(field.grid()) + 1;
        let bytes = corners.as_u64vec3().element_product() * POINT_BYTES;
        // Each round of spreading reads what the one before wrote, and writes the other.
        let points = [(); 2].map(|()| buffer(device, LABEL, bytes, wgpu::BufferUsages::STORAGE));
        let found = buffer(
            device,
            "distill surface points found",
            u64::from(field.capacity().max(1)) * FOUND_BYTES,
            wgpu::BufferUsages::STORAGE,
        );
        let read = field.read_group(device, &SparseSdf::read_layout(device));
        let dispatch = |pipeline: &wgpu::ComputePipeline, told: u32, from: usize, over| {
            let told = uniform_buffer(device, LABEL, &[told, 0, 0, 0]);
            let buffers = [
                (0, &points[from]),
                (1, &points[1 - from]),
                (2, &found),
                (3, &told),
                (4, field.brick_cells()),
                (5, field.counter()),
            ];
            let group = buffer_group(device, LABEL, &self.prepare_layout, &buffers);
            Dispatch {
                pipeline: pipeline.clone(),
                groups: vec![(0, read.clone()), (2, group)],
                over,
            }
        };
        let mut dispatches: Vec<_> = (first.into_iter())
            .map(|(pipeline, told, over)| dispatch(pipeline, told, 1, over))
            .collect();
        let mut from = 0;
        for reach in reaches(field.grid()) {
            let over = Over::grid(WORKGROUP_SIZE, corners);
            dispatches.push(dispatch(&self.spread, reach, from, over));
            from = 1 - from;
        }
        let known = buffer_group(device, LABEL, &self.known_layout, &[(0, &points[from])]);
        (dispatches, known)
    }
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
        let module = shaders::compile(shaders::TRUE_DISTANCES).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(u64::from(binding_size(&module, "known")), POINT_BYTES);
        assert_eq!(u64::from(binding_size(&module, "found")) * 8, FOUND_BYTES);
    }
}

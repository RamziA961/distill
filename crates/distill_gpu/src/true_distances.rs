//! Measuring a field's distances again from its own surface, for the steps after one that
//! bent, stretched or displaced it. See `true_distances.wesl`.

use distill_core::SdfGrid;
use glam::UVec3;

use crate::{
    Banded, SparseSdf, StepRunner,
    shaders::{self, ShaderError},
    sparse,
    step::Writer,
    wgpu_helpers::{
        buffer, buffer_group, dispatch_over, group_layout, pipeline, pipeline_layout, read,
        read_write, shader, uniform, uniform_buffer,
    },
};

/// Must match `@workgroup_size` of `seed`, `find`, `gather` and `spread` in `true_distances.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// Bytes of a `SurfacePoint` in `true_distances.wesl`.
pub(crate) const POINT_BYTES: u64 = 8;

/// Bytes of the points found in each brick: one packed in a word for each of its cell's
/// corners.
pub(crate) const FOUND_BYTES: u64 = 8 * 4;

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
            &[read(0), read_write(1), read_write(2), uniform(3)],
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

    /// Records the pass writing `input`'s distances, measured again, into `output`, two
    /// fields on the same grid, as [`StepRunner::run`] does a script's.
    pub fn run(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        runner: &StepRunner,
        input: Banded,
        output: Banded,
    ) {
        let cells = sparse::cells(input.field.grid());
        let points = self.points(device, input.field);
        let prepare = |pass: &mut wgpu::ComputePass| {
            pass.set_bind_group(2, &points.first, &[]);
            pass.set_pipeline(&self.find);
            dispatch_over(pass, WORKGROUP_SIZE, cells);
            pass.set_pipeline(&self.gather);
            dispatch_over(pass, WORKGROUP_SIZE, cells + 1);
            self.spread(pass, &points, cells);
        };
        let writer = Writer {
            corners: &self.corners,
            values: vec![0; 4],
            // What it reads is not checked: it reads its input at the surface alone.
            nudge: 0.0,
            prepare: Some((&prepare, &points.known)),
        };
        runner.write(device, encoder, &writer, &self.bricks, input, output);
    }

    /// Records the pass writing `input`'s distances, measured again roughly, into `output`,
    /// two fields held at their cells' corners alone, as [`StepRunner::run_corners`] does a
    /// script's: so a rough look sees the steps after reach as far as they will.
    pub fn run_corners(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        runner: &StepRunner,
        input: &SparseSdf,
        output: &SparseSdf,
    ) {
        let cells = sparse::cells(input.grid());
        let points = self.points(device, input);
        let prepare = |pass: &mut wgpu::ComputePass| {
            pass.set_bind_group(2, &points.first, &[]);
            pass.set_pipeline(&self.seed);
            dispatch_over(pass, WORKGROUP_SIZE, cells + 1);
            self.spread(pass, &points, cells);
        };
        let writer = Writer {
            corners: &self.rough,
            values: vec![0; 4],
            nudge: 0.0,
            prepare: Some((&prepare, &points.known)),
        };
        runner.write_corners(device, encoder, &writer, input, output);
    }

    /// Records the rounds passing `points` on from corner to corner of a grid of `cells`.
    fn spread(&self, pass: &mut wgpu::ComputePass, points: &Points, cells: UVec3) {
        pass.set_pipeline(&self.spread);
        for round in &points.rounds {
            pass.set_bind_group(2, round, &[]);
            dispatch_over(pass, WORKGROUP_SIZE, cells + 1);
        }
    }

    /// Room for the points of `field`'s surface.
    fn points(&self, device: &wgpu::Device, field: &SparseSdf) -> Points {
        let grid = field.grid();
        let cells = sparse::cells(grid);
        let points = |label| {
            let corners = (cells + 1).as_u64vec3().element_product();
            buffer(
                device,
                label,
                corners * POINT_BYTES,
                wgpu::BufferUsages::STORAGE,
            )
        };
        // Each pass reads what the one before wrote.
        let points = [
            points("distill surface points"),
            points("distill surface points spread"),
        ];
        let found = buffer(
            device,
            "distill surface points found",
            u64::from(field.capacity().max(1)) * FOUND_BYTES,
            wgpu::BufferUsages::STORAGE,
        );
        let prepare_group = |from: usize, reach: u32| {
            let reach = uniform_buffer(device, "distill surface points reach", &[reach, 0, 0, 0]);
            buffer_group(
                device,
                "distill surface points",
                &self.prepare_layout,
                &[
                    (0, &points[from]),
                    (1, &points[1 - from]),
                    (2, &found),
                    (3, &reach),
                ],
            )
        };
        // The first of `points` is written first, and by each round the other.
        let first = prepare_group(1, 0);
        let rounds: Vec<_> = reaches(grid)
            .enumerate()
            .map(|(round, reach)| prepare_group(round % 2, reach))
            .collect();
        let known = buffer_group(
            device,
            "distill surface points known",
            &self.known_layout,
            &[(0, &points[rounds.len() % 2])],
        );
        Points {
            first,
            rounds,
            known,
        }
    }
}

/// What the passes finding the points of a field's surface bind.
struct Points {
    /// For the passes finding the first points.
    first: wgpu::BindGroup,
    /// For each round of spreading them.
    rounds: Vec<wgpu::BindGroup>,
    /// The points each corner knows of in the end, for the passes writing the output.
    known: wgpu::BindGroup,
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

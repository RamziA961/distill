//! A pipeline's steps run at cells' corners alone, in the render world: far cheaper than a
//! run, as no brick is filled. A rough look finds where the result reaches from it, and a
//! forecast how many bricks a run would take.

use std::sync::Arc;

use bevy::render::{
    render_resource::CommandEncoder,
    renderer::{RenderDevice, RenderQueue},
};
use distill_core::SdfGrid;
use distill_gpu::{
    Band, BrickTally, ReadbackError, SparseSdf, StepCount, StepCounts, Voxelization,
};

use crate::{
    FieldSource,
    render_jobs::Encoder,
    slabs::{Slabs, record_slabs, record_steps},
    steps::{GpuSteps, StepProgram, StepsWork},
    voxelization::GpuVoxelizer,
};

/// The most corners the mesh is sampled at before any of it is timed: about as many as the
/// largest rough look has, which a GPU does in a few milliseconds for most meshes. Only a
/// finer grid is split, and pays for it in frames waited.
const FIRST_CORNERS: u64 = 1 << 22;

/// What a run at corners is of.
#[derive(Clone)]
pub(super) struct CornersPlan {
    pub(super) source: FieldSource,
    /// The program of each step that runs, in order.
    pub(super) programs: Arc<[Arc<StepProgram>]>,
    pub(super) grid: SdfGrid,
    pub(super) bands: Bands,
    /// How far to nudge what the steps read to see whether it matters, or 0 not to: see
    /// [`distill_gpu::StepRunner::corners_work`].
    pub(super) nudge: f32,
}

/// How far from its surface each field of a run holds its values, in voxels.
#[derive(Clone, Debug)]
pub(super) struct Bands {
    /// What the steps start from.
    pub(super) source: Band,
    /// The output of each step that runs, in order.
    pub(super) steps: Vec<Band>,
}

impl Bands {
    /// The surface's band for each of `steps` steps.
    pub(super) fn surface(steps: usize) -> Self {
        Self {
            source: Band::SURFACE,
            steps: vec![Band::SURFACE; steps],
        }
    }
}

/// The GPU, and what in the render world works on it.
pub(super) struct Gpu<'a> {
    pub(super) device: &'a RenderDevice,
    pub(super) queue: &'a RenderQueue,
    pub(super) voxelizer: &'a GpuVoxelizer,
    pub(super) steps: &'a GpuSteps,
}

/// Steps run at corners alone, partly recorded.
pub(super) struct CornersRun {
    plan: CornersPlan,
    part: Part,
    tally: BrickTally,
}

/// The part of a [`CornersRun`] being recorded, in slabs.
#[derive(Default)]
enum Part {
    #[default]
    Start,
    /// The layers of corners the mesh is sampled at.
    Mesh(Box<Voxelization>, Slabs),
    Steps(Box<Steps>),
}

/// The steps' part: its slabs' items are those of their work.
struct Steps {
    slabs: Slabs,
    work: StepsWork,
    /// What the steps start from, and one more field: each step reads the one the step
    /// before wrote, and writes the other.
    fields: [SparseSdf; 2],
}

impl CornersRun {
    pub(super) fn new(plan: CornersPlan, device: &RenderDevice) -> Self {
        let fields = plan.programs.len() as u32 + 1;
        Self {
            plan,
            part: Part::Start,
            tally: BrickTally::new(device.wgpu_device(), fields),
        }
    }

    /// Records as much more of it as may be in flight, calling `done` after each step with
    /// its index and what it wrote, and returns whether all of it now is.
    pub(super) fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut Encoder,
        mut done: impl FnMut(&mut CommandEncoder, usize, &SparseSdf),
    ) -> bool {
        let (device, queue) = (gpu.device, gpu.queue);
        let wgpu_device = device.wgpu_device();
        if matches!(self.part, Part::Start)
            && !(gpu.steps).looks_are_built(device, self.plan.programs.iter())
        {
            return false;
        }
        loop {
            self.part = match std::mem::take(&mut self.part) {
                Part::Start => match &self.plan.source {
                    FieldSource::Mesh(bvh) => {
                        let CornersPlan { grid, bands, .. } = &self.plan;
                        let meshes = &gpu.voxelizer.meshes;
                        let mesh = meshes.prepare(wgpu_device, bvh, grid, bands.source, None);
                        let (layers, corners) = mesh.coarse_layers();
                        Part::Mesh(
                            Box::new(mesh),
                            Slabs::starting_with(layers, corners, FIRST_CORNERS),
                        )
                    }
                    FieldSource::Blank(work_box) => {
                        let distance = work_box.blank_distance();
                        let blanks = &gpu.voxelizer.blanks;
                        let start =
                            blanks.record(wgpu_device, encoder.get(), &self.plan.grid, distance);
                        self.steps_from(start, gpu, encoder)
                    }
                },
                Part::Mesh(mesh, mut slabs) => {
                    let meshes = &gpu.voxelizer.meshes;
                    let all = record_slabs(&mut slabs, device, queue, encoder, |e, part, t| {
                        meshes.record_coarse(wgpu_device, e.get(), &mesh, part, t);
                    });
                    if !all {
                        self.part = Part::Mesh(mesh, slabs);
                        return false;
                    }
                    meshes.record_count(encoder.get(), &mesh);
                    self.steps_from(mesh.into_field(), gpu, encoder)
                }
                Part::Steps(mut steps) => {
                    let Steps {
                        slabs,
                        work,
                        fields,
                    } = &mut *steps;
                    let tally = &mut self.tally;
                    let all =
                        record_steps(slabs, work, device, queue, encoder, |commands, step| {
                            let output = &fields[(step + 1) % 2];
                            tally.record(commands, output);
                            done(commands, step, output);
                        });
                    self.part = Part::Steps(steps);
                    return all;
                }
            };
        }
    }

    /// Plans the steps' work from `start`, just recorded.
    fn steps_from(&mut self, start: SparseSdf, gpu: &Gpu, encoder: &mut Encoder) -> Part {
        self.tally.record(encoder.get(), &start);
        let CornersPlan {
            source,
            programs,
            grid,
            bands,
            nudge,
        } = &self.plan;
        let other =
            SparseSdf::new(gpu.device.wgpu_device(), grid, 0).expect("one brick fits any GPU");
        let fields = [start, other];
        let work = programs.iter().enumerate().map(|(step, program)| {
            let [input, output] = [step, step + 1].map(|field| &fields[field % 2]);
            // An object with nothing in it is exact everywhere.
            let blank = step == 0 && matches!(source, FieldSource::Blank(_));
            let nudge = if blank { 0.0 } else { *nudge };
            let output = output.banded(bands.steps[step]);
            (gpu.steps).corners_work(gpu.device, program, input, output, nudge)
        });
        let work = StepsWork::new(work.collect());
        Part::Steps(Box::new(Steps {
            slabs: Slabs::of_steps(work.items()),
            work,
            fields,
        }))
    }

    /// What the last step wrote, once all of it is recorded.
    pub(super) fn result(&self) -> &SparseSdf {
        match &self.part {
            Part::Steps(steps) => &steps.fields[steps.work.steps() % 2],
            _ => unreachable!("the steps are recorded last"),
        }
    }

    /// Has what it counted read back, once all of it is recorded.
    pub(super) fn counts(self, encoder: &mut Encoder) -> CornersCounts {
        let counts = self.tally.finish();
        let reading = counts.clone();
        encoder.after_submit(move || reading.start());
        CornersCounts(counts)
    }
}

/// What steps run at corners counted, on its way back from the GPU.
pub(super) struct CornersCounts(StepCounts);

/// What steps run at corners counted.
pub(super) struct Counted {
    /// The bricks what they start from needs.
    pub(super) source: u32,
    /// What each step that runs needs and read.
    pub(super) steps: Vec<StepCount>,
}

impl Counted {
    /// The most bricks a field needs.
    pub(super) fn bricks(&self) -> u32 {
        let steps = self.steps.iter().map(|count| count.bricks);
        steps.fold(self.source, u32::max)
    }
}

impl CornersCounts {
    /// The counts, once back, without waiting.
    pub(super) fn poll(&self, device: &RenderDevice) -> Option<Result<Counted, ReadbackError>> {
        let counts = self.0.poll(device.wgpu_device())?;
        Some(counts.map(|mut counts| Counted {
            source: counts.remove(0).bricks,
            steps: counts,
        }))
    }
}

//! Runs a pipeline's steps only at the corners of cells, in the render world. This is far
//! cheaper than a full run, because no bricks are filled. A rough look uses it to find how far
//! the result reaches, and a forecast to count how many bricks a run would take.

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
    gpu::{
        jobs::Encoder,
        slabs::{Slabs, record_slabs, record_steps},
    },
    steps::{GpuSteps, Purpose, StepProgram, StepsWork},
    voxelization::GpuVoxelizer,
};

/// The most corners at which to sample the mesh before any of that work has been timed. This is
/// about as many as the largest rough look has, which a GPU does in a few milliseconds for most
/// meshes. Only a finer grid is split up, which costs it a few frames of waiting.
const FIRST_CORNERS: u64 = 1 << 22;

/// What to run at the corners.
#[derive(Clone)]
pub(super) struct CornersPlan {
    pub(super) source: FieldSource,
    /// The program of each step that runs, in order.
    pub(super) programs: Arc<[Arc<StepProgram>]>,
    pub(super) grid: SdfGrid,
    pub(super) bands: Bands,
    /// How much to move the values that the steps read, to see whether they matter. 0 means not
    /// to check this. See [`distill_gpu::StepRunner::corners_work`].
    pub(super) nudge: f32,
}

/// How far from its surface each field of a run holds its values, in voxels.
#[derive(Clone, Debug)]
pub(super) struct Bands {
    /// For the field that the steps start from.
    pub(super) source: Band,
    /// For the output of each step that runs, in order.
    pub(super) steps: Vec<Band>,
}

impl Bands {
    /// Just the surface's band, for each of `steps` steps.
    pub(super) fn surface(steps: usize) -> Self {
        Self {
            source: Band::SURFACE,
            steps: vec![Band::SURFACE; steps],
        }
    }
}

/// The GPU, and what the render world uses to work on it.
pub(super) struct Gpu<'a> {
    pub(super) device: &'a RenderDevice,
    pub(super) queue: &'a RenderQueue,
    pub(super) voxelizer: &'a GpuVoxelizer,
    pub(super) steps: &'a GpuSteps,
}

/// Steps that run only at the corners, partly recorded.
pub(super) struct CornersRun {
    plan: CornersPlan,
    part: Part,
    tally: BrickTally,
}

/// The part of a [`CornersRun`] that is being recorded, in slabs.
#[derive(Default)]
enum Part {
    #[default]
    Start,
    /// Sampling the mesh. The items are layers of corners.
    Mesh(Box<Voxelization>, Slabs),
    Steps(Box<Steps>),
}

/// Running the steps. The items of its slabs are those of the steps' work.
struct Steps {
    slabs: Slabs,
    work: StepsWork,
    /// The field that the steps start from, and one more. Each step reads the field that the
    /// step before it wrote, and writes the other one.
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

    /// Records as much more of the run as may be in flight, and returns whether all of it has
    /// now been recorded. After each step, calls `done` with the step's index and the field that
    /// it wrote.
    pub(super) fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut Encoder,
        mut done: impl FnMut(&mut CommandEncoder, usize, &SparseSdf),
    ) -> bool {
        let (device, queue) = (gpu.device, gpu.queue);
        let wgpu_device = device.wgpu_device();
        if matches!(self.part, Part::Start)
            && !(gpu.steps).build(
                encoder.compiler(),
                self.plan.programs.iter(),
                Purpose::Corners,
            )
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

    /// Plans the steps' work, which begins with `start`, a field that has just been recorded.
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
            // An object without a mesh starts from a field that is exact everywhere.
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

    /// The field that the last step wrote, once all of the run has been recorded.
    pub(super) fn result(&self) -> &SparseSdf {
        match &self.part {
            Part::Steps(steps) => &steps.fields[steps.work.steps() % 2],
            _ => unreachable!("the steps are recorded last"),
        }
    }

    /// Starts reading back what the run counted, once all of it has been recorded.
    pub(super) fn counts(self, encoder: &mut Encoder) -> CornersCounts {
        let counts = self.tally.finish();
        let reading = counts.clone();
        encoder.after_submit(move || reading.start());
        CornersCounts(counts)
    }
}

/// What steps that ran at the corners counted, on its way back from the GPU.
pub(super) struct CornersCounts(StepCounts);

/// What steps that ran at the corners counted.
pub(super) struct Counted {
    /// The number of bricks that the field they start from needs.
    pub(super) source: u32,
    /// What each step that runs needs, and how far it read.
    pub(super) steps: Vec<StepCount>,
}

impl Counted {
    /// The largest number of bricks that any of the fields needs.
    pub(super) fn bricks(&self) -> u32 {
        let steps = self.steps.iter().map(|count| count.bricks);
        steps.fold(self.source, u32::max)
    }
}

impl CornersCounts {
    /// The counts, if they have arrived. This does not wait.
    pub(super) fn poll(&self, device: &RenderDevice) -> Option<Result<Counted, ReadbackError>> {
        let counts = self.0.poll(device.wgpu_device())?;
        Some(counts.map(|mut counts| Counted {
            source: counts.remove(0).bricks,
            steps: counts,
        }))
    }
}

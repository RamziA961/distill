//! A rough look at what an entity's steps compute, in the render world, so its grid can
//! be fitted to the result before the mesh is voxelized: see [`crate::GridRoom`]. The mesh
//! is voxelized at cells' corners alone over the largest box the grid may take, each step
//! that runs is run there at corners, and where the result reaches is read back. The same
//! is then done over the box where that found a surface, with corners closer together, for
//! parts too thin for the first to see.
//!
//! Far from the mesh a corner costs little: on the example cow, at the corners' spacing
//! used, a look takes the GPU about 12 ms. A long pipeline's is spread over frames, as its
//! runs are.

use std::{collections::VecDeque, sync::Arc};

use bevy::{
    ecs::system::{
        SystemParamItem,
        lifetimeless::{Read, SRes},
    },
    prelude::*,
    render::{
        RenderApp,
        renderer::{RenderDevice, RenderQueue},
    },
};
use distill_core::SdfGrid;
use distill_gpu::{
    BrickTally, CornerExtent, ExtentCheck, ExtentProbe, Reads, SparseSdf, StepCounts,
};

use crate::{
    FieldSource,
    render_jobs::{Encoder, RenderJob, add_render_jobs},
    slabs::{Slabs, record_steps},
    steps::{GpuSteps, SharedSteps, StepProgram, StepsWork},
    voxelization::{GpuVoxelizer, both_looks, closer_grid, fits_gpu, with_inputs},
};

/// Asks for a rough look at what an entity's steps compute, until it is in.
#[derive(Component, Clone, Debug)]
pub(super) struct RoughLook {
    /// What the steps compute, as [`crate::GridRoom`] knows it.
    pub(super) steps: u64,
    /// The grid to look over.
    pub(super) grid: SdfGrid,
    /// The program of each step that runs, in order.
    pub(super) programs: Arc<[Arc<StepProgram>]>,
    /// How far to nudge each value a step reads to see whether its result depends on it:
    /// see [`crate::voxelization::expected_interpolation_error`].
    pub(super) nudge: f32,
}

/// The render world's check of where a field of corners reaches.
#[derive(Resource)]
pub(super) struct GpuExtentCheck(ExtentCheck);

pub(super) struct RoughPlugin;

impl Plugin for RoughPlugin {
    fn build(&self, app: &mut App) {
        add_render_jobs::<Look>(app);
    }

    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        let device = render_app.world().resource::<RenderDevice>();
        match ExtentCheck::new(device.wgpu_device()) {
            Ok(check) => {
                render_app.insert_resource(GpuExtentCheck(check));
            }
            Err(error) => {
                error!(
                    "Cannot build the rough look at a result; room and how far steps read \
                     will follow each run alone: {error}"
                );
            }
        }
    }
}

/// Looking roughly at an entity's result.
pub(super) struct Look;

pub(super) struct Job {
    source: FieldSource,
    look: RoughLook,
    stage: Stage,
    /// What the first look found, once the closer one is under way.
    first: Option<Found>,
}

/// How far a [`Job`]'s look has got.
#[derive(Default)]
enum Stage {
    #[default]
    Start,
    Recording(Box<Recording>),
    /// Recorded, with what it finds on its way back.
    Sent(Sent),
}

/// What a look finds, on its way back from the GPU.
struct Sent {
    /// The checks not back yet of where the result reaches, then each input the grid must
    /// hold all of.
    probes: VecDeque<ExtentProbe>,
    /// What those that are back found, in order.
    extents: Vec<CornerExtent>,
    counts: StepCounts,
}

impl Sent {
    /// What the look found, once all of it is back.
    fn poll(&mut self, device: &RenderDevice) -> Option<Result<Found, String>> {
        let device = device.wgpu_device();
        while let Some(probe) = self.probes.front() {
            match probe.poll(device)? {
                Ok(extent) => self.extents.push(extent),
                Err(error) => return Some(Err(error.to_string())),
            }
            self.probes.pop_front();
        }
        let reads = (self.counts.poll(device)?)
            .map(|counts| counts.iter().map(|count| count.reads).collect())
            .map_err(|error| error.to_string());
        let mut extents = std::mem::take(&mut self.extents).into_iter();
        Some(Ok(Found {
            extent: extents.next().expect("the result is always checked"),
            inputs: extents.collect(),
            reads,
        }))
    }
}

/// What a rough look found.
pub(super) struct Found {
    /// Where the result reaches.
    pub(super) extent: CornerExtent,
    /// Where each input reaches of those steps that need all of its surface in the grid.
    pub(super) inputs: Vec<CornerExtent>,
    /// How far past its output's band each step that runs reads, in order, or why that could
    /// not be read back.
    pub(super) reads: Result<Vec<Reads>, String>,
}

/// A rough look partly recorded: its slabs' items are those of its steps' work.
struct Recording {
    slabs: Slabs,
    work: StepsWork,
    /// What the steps start from, and one more field: each step reads the one the step
    /// before wrote, and writes the other.
    fields: [SparseSdf; 2],
    tally: BrickTally,
    /// The checks of where inputs the grid must hold all of reach.
    inputs: Vec<ExtentProbe>,
}

/// How a rough look ended, for the steps it was asked for: what it found, or why it could
/// not be made.
pub(super) struct Looked {
    pub(super) steps: u64,
    pub(super) found: Result<Found, String>,
}

impl RenderJob for Look {
    type Request = (Read<FieldSource>, Read<RoughLook>);
    type Filter = ();
    type Key = u64;
    type Job = Job;
    type Done = Looked;
    type Param = (
        Option<SRes<GpuVoxelizer>>,
        Option<SRes<SharedSteps>>,
        Option<SRes<GpuExtentCheck>>,
        SRes<RenderQueue>,
    );

    const LABEL: &'static str = "distill rough look";

    fn key((_, look): &(&FieldSource, &RoughLook)) -> u64 {
        look.steps
    }

    fn job((source, look): (&FieldSource, &RoughLook)) -> Job {
        Job {
            source: source.clone(),
            look: look.clone(),
            stage: Stage::default(),
            first: None,
        }
    }

    fn record(
        job: &mut Job,
        (voxelizer, steps, check, queue): &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<Looked> {
        let (Some(voxelizer), Some(steps), Some(check)) = (voxelizer, steps, check) else {
            let error = "the voxelizer, the steps or the check is unavailable";
            return Some(job.ended(Err(error.into())));
        };
        if let Stage::Sent(sent) = &mut job.stage {
            let found = match sent.poll(device)? {
                Ok(found) => job.found(found, device).map(Ok),
                Err(error) => Some(Err(error)),
            };
            if let Some(found) = found {
                return Some(job.ended(found));
            }
        }
        let mut recording = match std::mem::take(&mut job.stage) {
            Stage::Recording(recording) => recording,
            _ => Box::new(Recording::new(job, voxelizer, &steps.0, device, encoder)),
        };
        job.stage = if recording.record(job, &check.0, device, queue, encoder) {
            recording.send(&check.0, device, encoder)
        } else {
            Stage::Recording(recording)
        };
        None
    }
}

impl Job {
    fn ended(&self, found: Result<Found, String>) -> Looked {
        Looked {
            steps: self.look.steps,
            found,
        }
    }

    /// What the looks found together, now that the one sent found `found`; or `None` with a
    /// closer look to make over where that reaches.
    fn found(&mut self, found: Found, device: &RenderDevice) -> Option<Found> {
        // What the steps read is as the first look found it: it saw all of that.
        if let Some(rough) = self.first.take() {
            let inputs = rough.inputs.into_iter().zip(&found.inputs);
            return Some(Found {
                extent: both_looks(rough.extent, &found.extent),
                inputs: inputs
                    .map(|(rough, closer)| both_looks(rough, closer))
                    .collect(),
                reads: rough.reads,
            });
        }
        let fits = |grid: &SdfGrid| fits_gpu(Some(device), grid);
        let all = with_inputs(found.extent, &found.inputs);
        let Some(closer) = closer_grid(&all, &self.source.bounds(), fits) else {
            return Some(found);
        };
        self.first = Some(found);
        self.look.grid = closer;
        None
    }
}

impl Recording {
    /// Records what `job`'s steps start from, and plans their work.
    fn new(
        job: &Job,
        voxelizer: &GpuVoxelizer,
        steps: &GpuSteps,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Self {
        let Job { source, look, .. } = job;
        let wgpu_device = device.wgpu_device();
        // A submission of its own, apart from the steps'.
        encoder.split();
        let start = match source {
            FieldSource::Mesh(bvh) => {
                voxelizer
                    .meshes
                    .voxelize_corners(wgpu_device, encoder.get(), bvh, &look.grid)
            }
            FieldSource::Blank(work_box) => voxelizer.blanks.record(
                wgpu_device,
                encoder.get(),
                &look.grid,
                work_box.blank_distance(),
            ),
        };
        let other = SparseSdf::new(wgpu_device, &look.grid, 0).expect("one brick fits any GPU");
        let fields = [start, other];
        let work = look.programs.iter().enumerate().map(|(step, program)| {
            let [input, output] = [step, step + 1].map(|field| &fields[field % 2]);
            // An object with nothing in it is exact everywhere.
            let blank = step == 0 && matches!(source, FieldSource::Blank(_));
            let nudge = if blank { 0.0 } else { look.nudge };
            steps.corners_work(device, program, input, output, nudge)
        });
        let work = StepsWork::new(work.collect());
        Self {
            slabs: Slabs::of_steps(work.items()),
            work,
            fields,
            tally: BrickTally::new(wgpu_device, look.programs.len() as u32),
            inputs: Vec::new(),
        }
    }

    /// Records as much more of `job`'s look as may be in flight, and returns whether all of
    /// it now is.
    fn record(
        &mut self,
        job: &Job,
        check: &ExtentCheck,
        device: &RenderDevice,
        queue: &RenderQueue,
        encoder: &mut Encoder,
    ) -> bool {
        let Self {
            slabs,
            work,
            fields,
            tally,
            inputs,
        } = self;
        record_steps(slabs, work, device, queue, encoder, |commands, step| {
            let output = &fields[(step + 1) % 2];
            tally.record(commands, output);
            if job.look.programs[step].needs_whole_surface() {
                // Its output's surface is its input's.
                inputs.push(check.record(device.wgpu_device(), commands, output));
            }
        })
    }

    /// Records the check of where the result reaches, once the rest is recorded, and has it
    /// and what else the look finds read back.
    fn send(self, check: &ExtentCheck, device: &RenderDevice, encoder: &mut Encoder) -> Stage {
        let result = &self.fields[self.work.steps() % 2];
        let result = check.record(device.wgpu_device(), encoder.get(), result);
        let mut probes = VecDeque::from(self.inputs);
        probes.push_front(result);
        let counts = self.tally.finish();
        let (extents, reads) = (probes.clone(), counts.clone());
        encoder.after_submit(move || {
            extents.iter().for_each(ExtentProbe::start);
            reads.start();
        });
        Stage::Sent(Sent {
            extents: Vec::with_capacity(probes.len()),
            probes,
            counts,
        })
    }
}

//! A rough look at what an entity's steps compute, in the render world. The grid can then be
//! fitted to the result before the mesh is voxelized: see [`crate::GridRoom`].
//!
//! The mesh is voxelized only at the corners of cells, over the largest box that the grid may
//! take. Each step that runs then runs at those corners, and how far the result reaches is read
//! back. The same is done again over the box where a surface was found, with corners closer
//! together, to find parts that were too thin for the first look.
//!
//! Far from the mesh, a corner costs little. For the example cow, a look takes the GPU about 12
//! ms at the spacing used here. For a long pipeline, it is spread over several frames, as runs
//! are.

use std::collections::VecDeque;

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
use distill_gpu::{CornerExtent, ExtentCheck, ExtentProbe, Reads};

use super::{
    corners::{Bands, CornersCounts, CornersPlan, CornersRun, Gpu},
    wanted::StepSet,
};
use crate::{
    FieldSource,
    render_jobs::{Encoder, RenderJob, RequestId, add_render_jobs},
    steps::SharedSteps,
    voxelization::{GpuVoxelizer, both_looks, closer_grid, fits_gpu, with_inputs},
};

/// Asks for a rough look at what an entity's steps compute. Stays on the entity until the look
/// has arrived.
#[derive(Component, Clone, Debug)]
pub(super) struct RoughLook {
    pub(super) request: RequestId,
    pub(super) steps: StepSet,
    /// The grid to look over.
    pub(super) grid: SdfGrid,
    /// How much to move each value that a step reads, to see whether the result depends on it:
    /// see [`crate::voxelization::expected_interpolation_error`].
    pub(super) nudge: f32,
}

/// The render world's check of how far a field of corners reaches.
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

/// Takes a rough look at an entity's result.
pub(super) struct Look;

pub(super) struct Job {
    source: FieldSource,
    look: RoughLook,
    stage: Stage,
    /// What the first look found, once the closer one is under way.
    first: Option<Found>,
}

/// The progress of a [`Job`]'s look.
#[derive(Default)]
enum Stage {
    #[default]
    Start,
    Recording(Box<Recording>),
    /// The look has been recorded, and what it finds is on its way back.
    Sent(Sent),
}

/// What a look finds, on its way back from the GPU.
struct Sent {
    /// The checks that are not back yet. The first is of how far the result reaches, followed by
    /// one for each input that must lie completely in the grid.
    probes: VecDeque<ExtentProbe>,
    /// What the checks that are back found, in order.
    extents: Vec<CornerExtent>,
    counts: CornersCounts,
}

impl Sent {
    /// What the look found, once all of it is back.
    fn poll(&mut self, device: &RenderDevice) -> Option<Result<Found, String>> {
        while let Some(probe) = self.probes.front() {
            match probe.poll(device.wgpu_device())? {
                Ok(extent) => self.extents.push(extent),
                Err(error) => return Some(Err(error.to_string())),
            }
            self.probes.pop_front();
        }
        let reads = (self.counts.poll(device)?)
            .map(|counts| counts.steps.iter().map(|count| count.reads).collect())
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
    /// How far the result reaches.
    pub(super) extent: CornerExtent,
    /// How far the inputs reach of those steps that need the whole surface of their input in the
    /// grid.
    pub(super) inputs: Vec<CornerExtent>,
    /// How far each step that runs reads past its output's band, in order, or why this could not
    /// be read back.
    pub(super) reads: Result<Vec<Reads>, String>,
}

/// A rough look that is partly recorded.
struct Recording {
    run: CornersRun,
    /// The checks of how far the inputs reach that must lie completely in the grid.
    inputs: Vec<ExtentProbe>,
}

impl RenderJob for Look {
    type Request = (Read<FieldSource>, Read<RoughLook>);
    type Filter = ();
    type Key = RequestId;
    type Job = Job;
    /// What the look found, or why it could not be made.
    type Done = Result<Found, String>;
    type Param = (
        Option<SRes<GpuVoxelizer>>,
        Option<SRes<SharedSteps>>,
        Option<SRes<GpuExtentCheck>>,
        SRes<RenderQueue>,
    );

    const LABEL: &'static str = "distill rough look";

    fn key((_, look): &(&FieldSource, &RoughLook)) -> RequestId {
        look.request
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
    ) -> Option<Self::Done> {
        let (Some(voxelizer), Some(steps), Some(check)) = (voxelizer, steps, check) else {
            let error = "the voxelizer, the steps or the check is unavailable";
            return Some(Err(error.into()));
        };
        let gpu = Gpu {
            device,
            queue,
            voxelizer,
            steps: &steps.0,
        };
        if let Stage::Sent(sent) = &mut job.stage {
            let found = match sent.poll(device)? {
                Ok(found) => job.found(found, device).map(Ok),
                Err(error) => Some(Err(error)),
            };
            if let Some(found) = found {
                return Some(found);
            }
        }
        let mut recording = match std::mem::take(&mut job.stage) {
            Stage::Recording(recording) => recording,
            _ => Box::new(Recording::new(job, device)),
        };
        job.stage = if recording.record(job, &check.0, &gpu, encoder) {
            recording.send(&check.0, device, encoder)
        } else {
            Stage::Recording(recording)
        };
        None
    }
}

impl Job {
    /// Combines what the looks found, now that the last one sent has returned `found`. Returns
    /// `None` if a closer look is still to be made, over the box where a surface was found.
    fn found(&mut self, found: Found, device: &RenderDevice) -> Option<Found> {
        // For how far the steps read, use what the first look found, because it covered
        // everything.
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
    fn new(job: &Job, device: &RenderDevice) -> Self {
        let RoughLook {
            steps, grid, nudge, ..
        } = &job.look;
        let plan = CornersPlan {
            source: job.source.clone(),
            programs: steps.programs.clone(),
            grid: *grid,
            bands: Bands::surface(steps.programs.len()),
            nudge: *nudge,
        };
        Self {
            run: CornersRun::new(plan, device),
            inputs: Vec::new(),
        }
    }

    /// Records as much more of the look for `job` as may be in flight, and returns whether all
    /// of it has now been recorded.
    fn record(&mut self, job: &Job, check: &ExtentCheck, gpu: &Gpu, encoder: &mut Encoder) -> bool {
        let Self { run, inputs } = self;
        run.record(gpu, encoder, |commands, step, output| {
            if job.look.steps.programs[step].needs_whole_surface() {
                // The surface of this step's output is that of its input.
                inputs.push(check.record(gpu.device.wgpu_device(), commands, output));
            }
        })
    }

    /// Records the check of how far the result reaches, once everything else has been recorded.
    /// Then starts reading back what the look finds.
    fn send(self, check: &ExtentCheck, device: &RenderDevice, encoder: &mut Encoder) -> Stage {
        let result = check.record(device.wgpu_device(), encoder.get(), self.run.result());
        let mut probes = VecDeque::from(self.inputs);
        probes.push_front(result);
        let extents = probes.clone();
        encoder.after_submit(move || extents.iter().for_each(ExtentProbe::start));
        Stage::Sent(Sent {
            extents: Vec::with_capacity(probes.len()),
            probes,
            counts: self.run.counts(encoder),
        })
    }
}

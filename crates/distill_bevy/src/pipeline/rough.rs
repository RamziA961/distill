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

use std::sync::Arc;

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
use distill_core::{Bvh, SdfGrid};
use distill_gpu::{
    BrickTally, CornerExtent, ExtentCheck, ExtentProbe, ReadMap, SparseSdf, StepCounts,
};

use super::run::StepScript;
use crate::{
    BvhData,
    render_jobs::{Encoder, RenderJob, add_render_jobs},
    sdf::SharedSteps,
    slabs::{Slabs, record_slabs},
    voxelization::{GpuVoxelizer, both_looks, closer_grid, fits_gpu},
};

/// Asks for a rough look at what an entity's steps compute, until it is in.
#[derive(Component, Clone, Debug)]
pub(super) struct RoughLook {
    /// What the steps compute, as [`crate::GridRoom`] knows it.
    pub(super) steps: u64,
    /// The grid to look over.
    pub(super) grid: SdfGrid,
    /// The script and values of each step that runs, in order.
    pub(super) scripts: Arc<[StepScript]>,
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
    bvh: Bvh,
    look: RoughLook,
    /// What is recorded so far, until all of it is.
    recording: Option<Recording>,
    /// Once recorded, where the result reaches and how far each step reads, on their way
    /// back.
    sent: Option<(ExtentProbe, StepCounts)>,
    /// Where the result reaches, once back, while how far each step reads is not.
    extent: Option<CornerExtent>,
    /// What the first look found, once the closer one is under way.
    first: Option<(CornerExtent, Result<LookReads, String>)>,
}

/// At which depths each step that runs reads its input, in order: none for one that left
/// no reading.
pub(super) type LookReads = Vec<Option<ReadMap>>;

/// A rough look partly recorded: its slabs' first item is the mesh, the rest its steps.
struct Recording {
    slabs: Slabs,
    /// What the last item recorded wrote.
    field: Option<SparseSdf>,
    /// What the item before it wrote, for the next to write: two fields hold any number of
    /// steps.
    spare: Option<SparseSdf>,
    tally: BrickTally,
}

/// How a rough look ended: for the steps it was asked for, where the result reaches, or
/// why it could not be found, and with it at which depths each step that runs reads its
/// input, or why that could not be read back.
pub(super) struct Looked {
    pub(super) steps: u64,
    pub(super) found: Result<(CornerExtent, Result<LookReads, String>), String>,
}

impl RenderJob for Look {
    type Request = (Read<BvhData>, Read<RoughLook>);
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

    fn key((_, look): &(&BvhData, &RoughLook)) -> u64 {
        look.steps
    }

    fn job((BvhData(bvh), look): (&BvhData, &RoughLook)) -> Job {
        Job {
            bvh: bvh.clone(),
            look: look.clone(),
            recording: None,
            sent: None,
            extent: None,
            first: None,
        }
    }

    fn record(
        job: &mut Job,
        (voxelizer, steps, check, queue): &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<Looked> {
        let done = |found| {
            Some(Looked {
                steps: job.look.steps,
                found,
            })
        };
        let wgpu_device = device.wgpu_device();
        if let Some((probe, counts)) = &job.sent {
            if job.extent.is_none() {
                match probe.poll(wgpu_device)? {
                    Ok(extent) => job.extent = Some(extent),
                    Err(error) => return done(Err(error.to_string())),
                }
            }
            let reads = counts
                .poll(wgpu_device)?
                .map(|counts| counts.into_iter().map(|count| count.reads).collect())
                .map_err(|error| error.to_string());
            let extent = job.extent.take().expect("read above");
            job.sent = None;
            // How far the steps read is as the first look found it: it saw all they read.
            if let Some((rough, reads)) = job.first.take() {
                return done(Ok((both_looks(rough, &extent), reads)));
            }
            let closer = closer_grid(&extent, &job.bvh.bounds(), |grid| {
                fits_gpu(Some(device), grid)
            });
            let Some(closer) = closer else {
                return done(Ok((extent, reads)));
            };
            job.first = Some((extent, reads));
            job.look.grid = closer;
        }
        let (Some(voxelizer), Some(steps), Some(check)) = (voxelizer, steps, check) else {
            return done(Err(
                "the voxelizer, the steps or the check is unavailable".into()
            ));
        };
        let look = &job.look;
        let grid = &look.grid;
        let recording = job.recording.get_or_insert_with(|| Recording {
            slabs: Slabs::of_heavy(1 + look.scripts.len() as u32),
            field: None,
            spare: None,
            tally: BrickTally::new(wgpu_device, look.scripts.len() as u32),
        });
        let Recording {
            slabs,
            field,
            spare,
            tally,
        } = recording;
        let recorded = record_slabs(slabs, device, queue, encoder, |commands, part, timer| {
            if let Some(timer) = timer {
                timer.begin(commands);
            }
            for item in part {
                let output = match (item.checked_sub(1), &*field) {
                    (Some(step), Some(input)) => {
                        let (script, values) = &look.scripts[step as usize];
                        let output = spare.take().unwrap_or_else(|| {
                            SparseSdf::new(wgpu_device, grid, 0).expect("one brick fits any GPU")
                        });
                        // One the GPU refuses passes its input through, as in a run; the run
                        // reports it.
                        _ = steps.0.run_corners(
                            device, commands, script, values, input, &output, look.nudge,
                        );
                        tally.record(commands, &output);
                        output
                    }
                    // The first item: the mesh.
                    _ => voxelizer
                        .0
                        .voxelize_corners(wgpu_device, commands, &job.bvh, grid),
                };
                *spare = field.replace(output);
            }
            if let Some(timer) = timer {
                timer.end(commands);
                timer.resolve(commands);
            }
        });
        if !recorded {
            return None;
        }
        let Recording { field, tally, .. } = job.recording.take().expect("made above");
        let field = field.expect("the mesh is recorded first");
        let probe = check.0.record(wgpu_device, encoder.get(), &field);
        let counts = tally.finish();
        let start = (probe.clone(), counts.clone());
        encoder.after_submit(move || {
            start.0.start();
            start.1.start();
        });
        job.sent = Some((probe, counts));
        None
    }
}

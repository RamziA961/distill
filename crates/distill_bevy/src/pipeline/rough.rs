//! A rough look at what an entity's steps compute, in the render world, so its grid can
//! be fitted to the result before the mesh is voxelized: see [`crate::GridRoom`]. The mesh
//! is voxelized at cells' corners alone over the largest box the grid may take, each step
//! that runs is run there at corners, and where the result reaches is read back.
//!
//! The look is recorded in one frame: far from the mesh a corner costs little, and on the
//! example cow, at the corners' spacing used, it takes the GPU about 12 ms.

use std::sync::Arc;

use bevy::{
    ecs::system::{
        SystemParamItem,
        lifetimeless::{Read, SRes},
    },
    prelude::*,
    render::{RenderApp, renderer::RenderDevice},
};
use distill_core::{Bvh, SdfGrid};
use distill_gpu::{
    BrickTally, CornerExtent, ExtentCheck, ExtentProbe, Reads, SparseSdf, StepCounts,
};

use super::run::StepScript;
use crate::{
    BvhData,
    render_jobs::{Encoder, RenderJob, add_render_jobs},
    sdf::SharedSteps,
    voxelization::GpuVoxelizer,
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
    /// Once recorded, where the result reaches and how far each step reads, on their way
    /// back.
    sent: Option<(ExtentProbe, StepCounts)>,
    /// Where the result reaches, once back, while how far each step reads is not.
    extent: Option<CornerExtent>,
}

/// How a rough look ended: for the steps it was asked for, where the result reaches, or
/// why it could not be found, and with it how far past its output's band each step that
/// runs reads, in order, or why that could not be read back.
pub(super) struct Looked {
    pub(super) steps: u64,
    pub(super) found: Result<(CornerExtent, Result<Vec<Reads>, String>), String>,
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
    );

    const LABEL: &'static str = "distill rough look";

    fn key((_, look): &(&BvhData, &RoughLook)) -> u64 {
        look.steps
    }

    fn job((BvhData(bvh), look): (&BvhData, &RoughLook)) -> Job {
        Job {
            bvh: bvh.clone(),
            look: look.clone(),
            sent: None,
            extent: None,
        }
    }

    fn record(
        job: &mut Job,
        (voxelizer, steps, check): &mut SystemParamItem<Self::Param>,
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
                .map(|counts| counts.iter().map(|count| count.reads).collect())
                .map_err(|error| error.to_string());
            return done(Ok((job.extent.expect("read above"), reads)));
        }
        let (Some(voxelizer), Some(steps), Some(check)) = (voxelizer, steps, check) else {
            return done(Err(
                "the voxelizer, the steps or the check is unavailable".into()
            ));
        };
        let grid = &job.look.grid;
        let commands = encoder.get();
        let mut field = voxelizer
            .0
            .voxelize_corners(wgpu_device, commands, &job.bvh, grid);
        let mut tally = BrickTally::new(wgpu_device, job.look.scripts.len() as u32);
        for (script, values) in job.look.scripts.iter() {
            let output = SparseSdf::new(wgpu_device, grid, 0).expect("one brick fits any GPU");
            // One the GPU refuses passes its input through, as in a run; the run reports it.
            _ = steps.0.run_corners(
                device,
                commands,
                script,
                values,
                &field,
                &output,
                job.look.nudge,
            );
            tally.record(commands, &output);
            // The encoder keeps what it uses until the GPU is done with it.
            field = output;
        }
        let probe = check.0.record(wgpu_device, commands, &field);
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

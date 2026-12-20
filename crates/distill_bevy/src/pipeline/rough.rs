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
use distill_gpu::{CornerExtent, ExtentCheck, ExtentProbe, SparseSdf};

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
                    "Cannot build the rough look at a result; grids will grow only after \
                     each run: {error}"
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
    /// Once recorded: the result on its way back, and the fields it is read from, kept
    /// until the GPU is done with them.
    sent: Option<(ExtentProbe, Vec<SparseSdf>)>,
}

/// How a rough look ended: for the steps it was asked for, where the result reaches on
/// the grid it looked over, or why it could not be found.
pub(super) struct Looked {
    pub(super) steps: u64,
    pub(super) found: Result<(CornerExtent, SdfGrid), String>,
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
        if let Some((probe, _)) = &job.sent {
            return match probe.poll(wgpu_device)? {
                Ok(extent) => done(Ok((extent, job.look.grid))),
                Err(error) => done(Err(error.to_string())),
            };
        }
        let (Some(voxelizer), Some(steps), Some(check)) = (voxelizer, steps, check) else {
            return done(Err(
                "the voxelizer, the steps or the check is unavailable".into()
            ));
        };
        let grid = &job.look.grid;
        let encoder_ref = encoder.get();
        let mut fields =
            vec![
                voxelizer
                    .0
                    .voxelize_corners(wgpu_device, encoder_ref, &job.bvh, grid),
            ];
        for (script, values) in job.look.scripts.iter() {
            let output = SparseSdf::new(wgpu_device, grid, 0).expect("one brick fits any GPU");
            let input = fields.last().expect("the mesh's field comes first");
            // One the GPU refuses passes its input through, as in a run; the run reports it.
            _ = steps
                .0
                .run_corners(device, encoder_ref, script, values, input, &output);
            fields.push(output);
        }
        let result = fields.last().expect("the mesh's field comes first");
        let probe = check.0.record(wgpu_device, encoder_ref, result);
        let start = probe.clone();
        encoder.after_submit(move || start.start());
        job.sent = Some((probe, fields));
        None
    }
}

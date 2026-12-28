//! Bevy plugins for distill. They build a BVH for each marked mesh, compute its SDF in the
//! render world, run a pipeline of scripts on it, and draw a raymarched preview of the result.
//!
//! Add all of it to an app with [`DistillPlugins`], and mark a mesh with [`BvhTargetMarker`] and
//! [`VoxelizeTargetMarker`]. From a mesh to a picture, this is what happens:
//!
//! 1. The mesh gets a BVH, as its [`FieldSource`].
//! 2. That is voxelized into a [`VoxelizedSdf`].
//! 3. The steps of its [`SdfPipeline`] run, which makes the [`SdfData`] that everything after them
//!    reads. The scripts of the steps are loaded and compiled as assets.
//! 4. The preview draws the result.

use bevy::{app::PluginGroupBuilder, prelude::*};

mod bvh;
mod gpu_types;
mod pipeline;
mod preview;
mod render_jobs;
mod script;
mod sdf;
#[cfg(test)]
mod shader_tests;
mod slabs;
mod source;
mod steps;
mod voxelization;

pub use bvh::BvhTargetMarker;
pub use pipeline::{Pipeline, PipelineStatus, PipelineStep, SdfPipeline, StepError, StepKind};
pub use preview::{
    PreviewView, RaymarchMaterial, RaymarchRenderTarget, SECTION_CONTOUR_VOXELS,
    SECTION_INSIDE_COLOR, SECTION_OUTSIDE_COLOR, SIGN_EDGE_COLOR, SIGN_SCALE_VOXELS,
    SIGN_THICK_COLOR, SIGN_THIN_COLOR, STEP_COUNT_SCALE, SectionAxis, SectionPlane, SectionView,
    SurfaceColor, ThinWalls,
};
pub use script::{CompiledScript, SCRIPT_EXTENSION, ScriptSource, Scripts};
pub use sdf::{FieldAt, FieldHandle, FieldId, SdfData, SparseFields};
pub use source::FieldSource;
pub use voxelization::{
    BRICK_BYTES, BrickBudget, Coarsened, FACE_NAMES, GridRoom, MeshBand, Sides, VoxelResolution,
    VoxelizeTargetMarker, VoxelizedSdf,
};

use bvh::BvhPlugin;
use pipeline::PipelinePlugin;
use preview::PreviewPlugin;
use script::ScriptPlugin;
use voxelization::VoxelizationPlugin;

/// All of distill's plugins: BVHs, voxelization, scripts, pipelines and the preview.
pub struct DistillPlugins;

impl PluginGroup for DistillPlugins {
    fn build(self) -> PluginGroupBuilder {
        PluginGroupBuilder::start::<Self>()
            .add(BvhPlugin)
            .add(VoxelizationPlugin)
            .add(ScriptPlugin)
            .add(PipelinePlugin)
            .add(PreviewPlugin)
    }
}

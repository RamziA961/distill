//! Bevy plugins for distill: a BVH for each marked mesh, its SDF computed in the render
//! world, a pipeline of scripts run on it, and a raymarched preview of the result.
//!
//! [`DistillPlugins`] adds them all. Each stage is its own plugin and component:
//! [`BvhPlugin`] gives a mesh's [`FieldSource`], [`VoxelizationPlugin`] a [`VoxelizedSdf`],
//! [`PipelinePlugin`] the [`SdfData`] everything downstream reads, and [`PreviewPlugin`]
//! draws it. [`ScriptPlugin`] loads and compiles the scripts pipelines run.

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

pub use bvh::{BvhPlugin, BvhTargetMarker};
pub use distill_gpu::{PendingSparseRead, ReadbackError};
pub use pipeline::{
    Operation, PIPELINE_EXTENSION, Pipeline, PipelinePlugin, PipelineStatus, PipelineStep,
    SdfPipeline, StepError, StepKind, StepScript, step_label,
};
pub use preview::{
    MAX_MARCH_STEEPNESS, PreviewPlugin, PreviewView, RaymarchMaterial, RaymarchMaterialExtension,
    RaymarchRenderTarget, SECTION_CONTOUR_VOXELS, SECTION_INSIDE_COLOR, SECTION_OUTSIDE_COLOR,
    SIGN_EDGE_COLOR, SIGN_SCALE_VOXELS, SIGN_THICK_COLOR, SIGN_THIN_COLOR, STEP_COUNT_SCALE,
    SectionAxis, SectionPlane, SectionPlaneMaterial, SectionView, SurfaceColor,
    THIN_WALL_DEFAULT_VOXELS, ThinWalls, march_steepness,
};
pub use script::{
    CompiledScript, SCRIPT_EXTENSION, ScriptPlugin, ScriptSource, ScriptSystems, Scripts,
};
pub use sdf::{FieldAt, FieldHandle, FieldId, SdfData, SparseFields};
pub use source::{FieldSource, WorkBox};
pub use voxelization::{
    BRICK_BYTES, BrickBudget, Coarsened, FACE_NAMES, GridRoom, MeshBand, Sides, VoxelResolution,
    VoxelizationPlugin, VoxelizationSystems, VoxelizeTargetMarker, VoxelizedSdf,
};

/// Every distill plugin: BVHs, voxelization, scripts, pipelines and the preview.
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

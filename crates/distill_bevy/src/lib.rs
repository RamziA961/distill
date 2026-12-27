//! Bevy plugins for distill. They build a BVH for each marked mesh, compute its SDF in the
//! render world, run a pipeline of scripts on it, and draw a raymarched preview of the result.
//!
//! [`DistillPlugins`] adds them all. Each stage has its own plugin and component:
//!
//! - [`BvhPlugin`] gives a mesh its [`FieldSource`].
//! - [`VoxelizationPlugin`] turns that into a [`VoxelizedSdf`].
//! - [`PipelinePlugin`] makes the [`SdfData`] that everything after it reads.
//! - [`PreviewPlugin`] draws the result.
//! - [`ScriptPlugin`] loads and compiles the scripts that pipelines run.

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
    Pipeline, PipelinePlugin, PipelineStatus, PipelineStep, SdfPipeline, StepError, StepKind,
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
pub use source::FieldSource;
pub use voxelization::{
    BRICK_BYTES, BrickBudget, Coarsened, FACE_NAMES, GridRoom, MeshBand, Sides, VoxelResolution,
    VoxelizationPlugin, VoxelizationSystems, VoxelizeTargetMarker, VoxelizedSdf,
};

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

//! Bevy plugins for distill: a BVH for each marked mesh, its SDF computed in the render
//! world, a script run on it, and a raymarched preview of the result.
//!
//! [`DistillPlugins`] adds them all. Each stage is its own plugin and component:
//! [`BvhPlugin`] gives a [`BvhData`], [`VoxelizationPlugin`] a [`VoxelizedSdf`],
//! [`ScriptPlugin`] the [`SdfData`] everything downstream reads, and [`PreviewPlugin`]
//! draws it.

use bevy::{app::PluginGroupBuilder, prelude::*};

mod bvh;
mod gpu_types;
mod preview;
mod script;
mod sdf;
#[cfg(test)]
mod shader_tests;
mod voxelization;

pub use bvh::{BvhData, BvhPlugin, BvhTargetMarker};
pub use preview::{
    PreviewPlugin, RaymarchMaterial, RaymarchMaterialExtension, RaymarchRenderTarget,
};
pub use script::{
    CompiledScript, SCRIPT_EXTENSION, ScriptPlugin, ScriptSource, ScriptStatus, Scripts, SdfScript,
};
pub use sdf::SdfData;
pub use voxelization::{
    VoxelizationPlugin, VoxelizationSystems, VoxelizeTargetMarker, VoxelizedSdf,
};

/// Every distill plugin: BVHs, voxelization, scripts and the preview.
pub struct DistillPlugins;

impl PluginGroup for DistillPlugins {
    fn build(self) -> PluginGroupBuilder {
        PluginGroupBuilder::start::<Self>()
            .add(BvhPlugin)
            .add(VoxelizationPlugin)
            .add(ScriptPlugin)
            .add(PreviewPlugin)
    }
}

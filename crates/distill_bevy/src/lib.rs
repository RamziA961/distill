//! Bevy plugins for distill: a BVH for each marked mesh, its SDF computed in the render
//! world, and a raymarched preview of it.

mod bvh;
mod gpu_types;
#[cfg(test)]
mod shader_tests;
mod voxelization;

pub use bvh::{BvhData, BvhPlugin, BvhTargetMarker};
pub use voxelization::{
    RaymarchMaterial, VoxelizationData, VoxelizationPlugin, VoxelizeTargetMarker,
    raymarch::RaymarchRenderTarget, raymarch_material::RaymarchMaterialExtension,
};

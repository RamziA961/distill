use bevy::prelude::*;

mod gpu_voxelize;

pub use gpu_voxelize::VoxelizedSdf;

/// Voxelizes every mesh marked with [`VoxelizeTargetMarker`] on the GPU once it has a BVH,
/// into a [`VoxelizedSdf`] that [`crate::ScriptPlugin`] turns into the entity's
/// [`crate::SdfData`].
pub struct VoxelizationPlugin;

impl Plugin for VoxelizationPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(gpu_voxelize::GpuVoxelizePlugin);
    }
}

/// Marks an entity whose mesh should get an SDF. It also needs a [`crate::BvhTargetMarker`].
#[derive(Debug, Clone, Component)]
pub struct VoxelizeTargetMarker;

/// The main-world systems that queue voxelization and hear back from the render world.
/// Systems that react to a mesh being voxelized run after them to do so in the same frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct VoxelizationSystems;

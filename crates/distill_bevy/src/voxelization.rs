//! Voxelizing: the grid each mesh is sampled on, and the voxelizer run in the render
//! world into a 3D texture.

use bevy::prelude::*;

mod gpu_voxelize;
mod room;

pub use gpu_voxelize::VoxelizedSdf;
pub(crate) use room::free_reach;
pub use room::{GridRoom, Sides};

/// Voxelizes every mesh marked with [`VoxelizeTargetMarker`] on the GPU once it has a BVH,
/// into a [`VoxelizedSdf`] that [`crate::ScriptPlugin`] turns into the entity's
/// [`crate::SdfData`].
pub struct VoxelizationPlugin;

impl Plugin for VoxelizationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VoxelResolution>()
            .add_plugins(gpu_voxelize::GpuVoxelizePlugin);
    }
}

/// How many voxels every mesh's grid has: as many as a cube this many voxels a side, spent
/// on the box around the mesh and the room its steps need. Changing it affects meshes
/// voxelized afterwards.
///
/// One budget for every mesh until it is chosen per mesh, from its size and finest features.
/// The default is 256 rather than 128 so that thin parts, such as the example cow's ears,
/// about a voxel thick at 128, hold their shape; a texture is then 64 MB.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoxelResolution(pub u32);

impl Default for VoxelResolution {
    fn default() -> Self {
        Self(256)
    }
}

/// Marks an entity whose mesh should get an SDF. It also needs a [`crate::BvhTargetMarker`].
#[derive(Debug, Clone, Component)]
pub struct VoxelizeTargetMarker;

/// The main-world systems that queue voxelization and hear back from the render world.
/// Systems that react to a mesh being voxelized run after them to do so in the same frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct VoxelizationSystems;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meshes_are_voxelized_at_256_unless_set() {
        assert_eq!(VoxelResolution::default(), VoxelResolution(256));
    }
}

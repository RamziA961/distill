//! Voxelizing: the grid each mesh is sampled on, and the voxelizer run in the render
//! world into a sparse field.

use bevy::prelude::*;

mod budget;
mod fitted;
mod gpu_voxelize;
mod looks;
mod room;
mod sides;
mod voxelized;

pub use budget::{BRICK_BYTES, BrickBudget, Coarsened, VoxelResolution};
pub(crate) use budget::{BrickLimit, fits_gpu};
pub(crate) use fitted::{FittedGrid, expected_interpolation_error, free_reach};
pub(crate) use gpu_voxelize::GpuVoxelizer;
pub(crate) use looks::{both_looks, closer_grid, rough_grid, with_inputs};
pub use room::GridRoom;
pub use sides::{FACE_NAMES, Sides};
#[cfg(test)]
pub(crate) use voxelized::Progress;
pub use voxelized::{MeshBand, VoxelizedSdf};

/// Voxelizes every mesh marked with [`VoxelizeTargetMarker`] on the GPU once it has a BVH,
/// into a [`VoxelizedSdf`] that [`crate::ScriptPlugin`] turns into the entity's
/// [`crate::SdfData`].
pub struct VoxelizationPlugin;

impl Plugin for VoxelizationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VoxelResolution>()
            .init_resource::<BrickBudget>()
            .add_plugins(gpu_voxelize::GpuVoxelizePlugin);
    }
}

/// Marks an entity whose mesh should get an SDF. It also needs a [`crate::BvhTargetMarker`],
/// or a blank [`crate::FieldSource`] in place of a mesh.
#[derive(Debug, Clone, Component)]
pub struct VoxelizeTargetMarker;

/// The main-world systems that queue voxelization and hear back from the render world.
/// Systems that react to a mesh being voxelized run after them to do so in the same frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct VoxelizationSystems;

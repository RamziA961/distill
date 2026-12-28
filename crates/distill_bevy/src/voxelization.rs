//! Voxelizing: chooses the grid on which each mesh is sampled, and runs the voxelizer in the
//! render world, which writes a sparse field.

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
pub use gpu_voxelize::FieldsUnavailable;
pub(crate) use gpu_voxelize::GpuVoxelizer;
pub(crate) use looks::{both_looks, closer_grid, rough_grid, with_inputs};
pub use room::GridRoom;
pub use sides::{FACE_NAMES, Sides};
#[cfg(test)]
pub(crate) use voxelized::Progress;
pub use voxelized::{MeshBand, VoxelizedSdf};

/// Voxelizes every mesh marked with [`VoxelizeTargetMarker`] on the GPU, once it has a BVH. The
/// result is a [`VoxelizedSdf`], which [`crate::pipeline::PipelinePlugin`] turns into the entity's
/// [`crate::SdfData`].
pub struct VoxelizationPlugin;

impl Plugin for VoxelizationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VoxelResolution>()
            .init_resource::<BrickBudget>()
            .add_plugins(gpu_voxelize::GpuVoxelizePlugin);
    }
}

/// Marks an entity that should get a field. If it has a mesh, it also needs a
/// [`BvhTargetMarker`](crate::BvhTargetMarker). If not, it needs a blank
/// [`FieldSource`](crate::FieldSource).
#[derive(Debug, Clone, Component)]
pub struct VoxelizeTargetMarker;

/// The systems in the main world that ask for voxelization and receive the answers of the render
/// world. Systems that react when a mesh is voxelized should run after these, to do so in the
/// same frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct VoxelizationSystems;

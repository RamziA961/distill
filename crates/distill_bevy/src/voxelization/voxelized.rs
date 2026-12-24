//! What a voxelized mesh's entity holds: its grid and field, how far from its surface the
//! field holds values in bricks, and the field it was voxelized into before.

use bevy::prelude::*;
use distill_core::{BRICK, SdfGrid};
use distill_gpu::{Band, ChosenBricks};

use super::Sides;
use crate::sdf::FieldHandle;

/// An entity's mesh, voxelized: the grid it covers, in the mesh's space, and its field.
/// Script steps read it to write the entity's [`crate::SdfData`].
#[derive(Component, Debug)]
pub struct VoxelizedSdf {
    pub grid: SdfGrid,
    /// The room left around the mesh's bounds, which the grid was fitted to.
    pub(crate) room: Sides,
    /// The resolution the grid was fitted with, and the most bricks it may take.
    pub(super) resolution: u32,
    pub(super) most_bricks: u32,
    /// The finest resolution its room and the GPU allow: [`Self::resolution`], unless
    /// [`Coarsened`] for its bricks.
    pub(super) finest: u32,
    /// The bricks it took, once voxelized.
    pub(super) bricks: ChosenBricks,
    /// How far from its surface its field holds values in bricks, in model units: the
    /// entity's [`MeshBand`] as it was voxelized.
    pub(crate) band: MeshBand,
    pub(crate) field: FieldHandle,
    /// Whether the field has been submitted to the GPU.
    pub(super) voxelized: bool,
}

impl VoxelizedSdf {
    /// How far from its surface its field holds values in bricks, past the band every field
    /// holds, in model units: as far as the pipeline's first step reads it.
    pub fn band(&self) -> MeshBand {
        self.band
    }

    pub fn is_voxelized(&self) -> bool {
        self.voxelized
    }

    /// The bricks it took, once voxelized: those sampled, and those copied from the field
    /// its mesh was voxelized into before.
    pub fn bricks(&self) -> ChosenBricks {
        self.bricks
    }

    /// The resolution its voxels are of: that asked for, or coarser for a grid too large
    /// at it.
    pub(crate) fn resolution(&self) -> u32 {
        self.resolution
    }

    /// The finest resolution its grid could have with the room it has, its bricks aside.
    pub(crate) fn finest(&self) -> u32 {
        self.finest
    }

    /// Has `entity`'s mesh, voxelized as this, voxelized again, for another room or band,
    /// from the bricks it holds. One not voxelized yet leaves those it was to start from.
    pub(crate) fn voxelize_again(&self, entity: &mut EntityCommands) {
        if self.voxelized {
            entity.insert(HeldBricks {
                grid: self.grid,
                field: self.field.clone(),
            });
        }
        entity.remove::<VoxelizedSdf>();
    }
}

/// On an entity whose mesh is voxelized again, the field it was voxelized into before,
/// until it is: its bricks are copied rather than sampled again where the voxels are the
/// same.
#[derive(Component)]
pub(super) struct HeldBricks {
    pub(super) grid: SdfGrid,
    pub(super) field: FieldHandle,
}

/// How much further from its surface than the band every field holds an entity's voxelized
/// mesh holds its values in bricks, in model units, inside and outside: as far as its
/// pipeline's first step reads it. Its pipeline sets it before the mesh is first voxelized,
/// and voxelizes the mesh again when it changes.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshBand {
    pub inside: f32,
    pub outside: f32,
}

impl MeshBand {
    /// How many cells deeper than the surface's its band is on `grid`, inside and outside
    /// together.
    pub(crate) fn deep_cells(self, grid: &SdfGrid) -> f32 {
        (self.inside.max(0.0) + self.outside.max(0.0)) / grid.voxel_size / BRICK as f32
    }

    /// Its band on `grid`, in voxels: the surface's, and as far again as it says.
    pub(crate) fn on(self, grid: &SdfGrid) -> Band {
        let voxels = |units: f32| units.max(0.0) / grid.voxel_size;
        Band {
            inside: Band::SURFACE.inside + voxels(self.inside),
            outside: Band::SURFACE.outside + voxels(self.outside),
        }
    }
}

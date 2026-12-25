//! What a voxelized mesh's entity holds: its grid and field, how far from its surface the
//! field holds values in bricks, and the field it was voxelized into before.

use bevy::prelude::*;
use distill_core::{BRICK, SdfGrid};
use distill_gpu::{Band, ChosenBricks};

use super::{Coarsened, Sides};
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
    /// The bricks it took, once voxelized.
    pub(super) bricks: ChosenBricks,
    /// How far from its surface its field holds values in bricks, in model units: the
    /// entity's [`MeshBand`] as it was voxelized.
    pub(crate) band: MeshBand,
    /// Whether it is of no mesh, and so exact everywhere with no bricks.
    pub(crate) blank: bool,
    pub(crate) field: FieldHandle,
    pub(super) progress: Progress,
}

/// How far voxelizing a mesh into its field has got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Progress {
    #[default]
    Waiting,
    /// The field has been submitted to the GPU.
    Done,
    /// It could not be voxelized; it is tried again when its grid is next fitted.
    Failed,
}

impl VoxelizedSdf {
    /// How far from its surface its field holds values in bricks, past the band every field
    /// holds, in model units: as far as the pipeline's first step reads it.
    pub fn band(&self) -> MeshBand {
        self.band
    }

    /// How far from its surface its field is exact, for the pipeline's first step to read.
    pub(crate) fn exact_band(&self) -> Band {
        if self.blank {
            Band::EVERYWHERE
        } else {
            self.band.on(&self.grid)
        }
    }

    pub fn is_voxelized(&self) -> bool {
        self.progress == Progress::Done
    }

    /// Whether voxelizing it failed, so nothing will run on it.
    pub(crate) fn has_failed(&self) -> bool {
        self.progress == Progress::Failed
    }

    /// The bricks it took, once voxelized: those sampled, and those copied from the field
    /// its mesh was voxelized into before.
    pub fn bricks(&self) -> ChosenBricks {
        self.bricks
    }

    /// How many bricks to give each step's output at first, before a run has shown what they
    /// take: twice the mesh's, as steps that add surface need more, or as many as the grid's
    /// faces have cells with no mesh, enough for a shape about its size.
    pub(crate) fn first_capacity(&self) -> u32 {
        if self.blank {
            let cells = self.grid.resolution.map(|n| n.div_ceil(BRICK));
            2 * (cells.x * cells.y + cells.y * cells.z + cells.z * cells.x)
        } else {
            self.bricks.count().saturating_mul(2)
        }
    }

    /// The resolution its voxels are of: that asked for, or coarser for a grid too large
    /// at it.
    pub(crate) fn resolution(&self) -> u32 {
        self.resolution
    }

    /// Has `entity`'s mesh, voxelized as this, voxelized again, for another room or band,
    /// from the bricks it holds. One not voxelized yet leaves those it was to start from.
    pub(crate) fn voxelize_again(&self, entity: &mut EntityCommands) {
        if self.is_voxelized() {
            entity.insert(HeldBricks {
                grid: self.grid,
                field: self.field.clone(),
            });
        }
        entity.remove::<VoxelizedSdf>();
    }

    /// Has `entity`'s mesh, voxelized as this, voxelized again as coarse as `bricks`, which it
    /// or its steps turned out to take, need to fit in `most`.
    pub(crate) fn coarsen(&self, entity: &mut EntityCommands, bricks: u32, most: u32) {
        let deep = self.band.deep_cells(&self.grid);
        let resolution = Coarsened::refit(self.resolution, bricks, most, deep);
        warn!(
            bricks,
            most,
            "Entity {:?} takes {bricks} bricks at resolution {}, more than the {most} allowed; \
             voxelizing it at {resolution} instead.",
            entity.id(),
            self.resolution
        );
        entity.remove::<VoxelizedSdf>().insert(Coarsened {
            resolution,
            bricks,
            most,
        });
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

#[cfg(test)]
impl VoxelizedSdf {
    /// A mesh on `grid` at `resolution`, as far voxelized as `progress` says.
    pub(crate) fn at(grid: SdfGrid, resolution: u32, progress: Progress) -> Self {
        Self {
            grid,
            room: Sides::ZERO,
            resolution,
            most_bricks: u32::MAX,
            bricks: ChosenBricks::default(),
            band: MeshBand::default(),
            blank: false,
            field: FieldHandle::new(),
            progress,
        }
    }
}

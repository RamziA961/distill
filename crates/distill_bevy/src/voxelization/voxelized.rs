//! What the entity of a voxelized mesh holds: its grid and field, how far from its surface the
//! field holds values in bricks, and the field that the mesh was voxelized into before.

use bevy::prelude::*;
use distill_core::{BRICK, SdfGrid};
use distill_gpu::{Band, ChosenBricks};

use super::{Coarsened, Sides};
use crate::sdf::FieldHandle;

/// The mesh of an entity as a field, before any step has run. The steps start from this. For their
/// result, see [`SdfData`](crate::SdfData).
#[derive(Component, Debug)]
pub struct VoxelizedSdf {
    /// Where the voxels are.
    pub grid: SdfGrid,
    /// The room around the mesh's bounds that the grid was fitted to.
    pub(crate) room: Sides,
    /// The resolution that the grid was fitted with, and the most bricks that it may take.
    pub(super) resolution: u32,
    pub(super) most_bricks: u32,
    /// The number of bricks that it took, once it has been voxelized.
    pub(super) bricks: ChosenBricks,
    /// How far from its surface the field holds values in bricks, in model units. This is the
    /// entity's [`MeshBand`] at the time it was voxelized.
    pub(crate) band: MeshBand,
    /// Whether there is no mesh. The field is then exact everywhere, and has no bricks.
    pub(crate) blank: bool,
    pub(crate) field: FieldHandle,
    pub(super) progress: Progress,
}

/// The progress of voxelizing a mesh into its field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Progress {
    #[default]
    Waiting,
    /// The field has been submitted to the GPU.
    Done,
    /// The mesh could not be voxelized. This is tried again the next time its grid is fitted.
    Failed,
}

impl VoxelizedSdf {
    /// How far from its surface the field holds values in bricks, beyond the band that every
    /// field holds, in model units. This is as far as the pipeline's first step reads.
    pub fn band(&self) -> MeshBand {
        self.band
    }

    /// How far from its surface the field is exact, for the pipeline's first step to read.
    pub(crate) fn exact_band(&self) -> Band {
        if self.blank {
            Band::EVERYWHERE
        } else {
            self.band.on(&self.grid)
        }
    }

    /// Whether voxelizing is done, so that the steps can run.
    pub fn is_voxelized(&self) -> bool {
        self.progress == Progress::Done
    }

    /// Whether voxelizing failed, so that nothing will run on it.
    pub(crate) fn has_failed(&self) -> bool {
        self.progress == Progress::Failed
    }

    /// The number of bricks that it took, once it has been voxelized: those that were sampled,
    /// and those that were copied from the field that the mesh was voxelized into before.
    pub fn bricks(&self) -> ChosenBricks {
        self.bricks
    }

    /// How many bricks to give each step's output at first, before a run has shown how many it
    /// takes. This is twice as many as the mesh has, because steps that add surface need more.
    /// Without a mesh, it is the number of cells on the grid's faces, which is enough for a
    /// shape of about that size.
    pub(crate) fn first_capacity(&self) -> u32 {
        if self.blank {
            let cells = self.grid.resolution.map(|n| n.div_ceil(BRICK));
            2 * (cells.x * cells.y + cells.y * cells.z + cells.z * cells.x)
        } else {
            self.bricks.count().saturating_mul(2)
        }
    }

    /// The resolution that its voxel size belongs to. This is the one that was asked for, or a
    /// coarser one if the grid would be too large.
    pub(crate) fn resolution(&self) -> u32 {
        self.resolution
    }

    /// Has the mesh of `entity`, which was voxelized as this, voxelized again with other room or
    /// another band, using the bricks that it holds. If it has not been voxelized yet, the
    /// bricks that it was going to start from are kept.
    pub(crate) fn voxelize_again(&self, entity: &mut EntityCommands) {
        if self.is_voxelized() {
            entity.insert(HeldBricks {
                grid: self.grid,
                field: self.field.clone(),
            });
        }
        entity.remove::<VoxelizedSdf>();
    }

    /// Has the mesh of `entity`, which was voxelized as this, voxelized again with a coarser
    /// grid. It or its steps turned out to take `bricks`, and the new grid is coarse enough for
    /// them to fit in `most`.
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

/// The field that an entity's mesh was voxelized into before, kept while the mesh is voxelized
/// again. Where the voxels are the same, its bricks are copied instead of sampled again.
#[derive(Component)]
pub(super) struct HeldBricks {
    pub(super) grid: SdfGrid,
    pub(super) field: FieldHandle,
}

/// How deep the bricks of an entity's voxelized mesh go, on the inside and on the outside, in model
/// units. This is on top of the few voxels around the surface that every field has.
///
/// A step may read deeper than the surface, for example to hollow a model with a thick wall. The
/// pipeline measures how deep its first step reads, and sets this. If it changes, the mesh is
/// voxelized again.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshBand {
    /// How much further the bricks reach into the solid.
    pub inside: f32,
    /// How much further the bricks reach out of the solid.
    pub outside: f32,
}

impl MeshBand {
    /// How many cells deeper than the surface's band this is on `grid`, inside and outside
    /// together.
    pub(crate) fn deep_cells(self, grid: &SdfGrid) -> f32 {
        (self.inside.max(0.0) + self.outside.max(0.0)) / grid.voxel_size / BRICK as f32
    }

    /// The whole band on `grid`, in voxels: the surface's band, plus what this adds.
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
    /// A mesh on `grid` at `resolution`, with the given `progress`.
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

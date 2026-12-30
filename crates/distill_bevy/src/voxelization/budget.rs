//! How fine meshes are voxelized, how much memory their fields may use, and what to give up if
//! they would use more.

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    render::renderer::{RenderAdapter, RenderDevice},
};
use distill_core::{BRICK, SdfGrid};
use distill_gpu::{SparseSdf, card_memory};

/// How fine the voxels of every mesh are. The box around the mesh gets as many voxels as a cube
/// with this many voxels along each side. The room that the steps need adds more voxels of the
/// same size, up to eight times as many in total. Beyond that, the voxels get coarser. If this
/// changes, meshes with a pipeline are fitted again. Other meshes use it the next time they are
/// voxelized.
///
/// All meshes share this setting until it can be chosen for each mesh, based on its size and its
/// finest features. Fields only have fine voxels near the surface, so the cost of a resolution
/// is its bricks, whose number grows with its square. The [`BrickBudget`] limits them, and a
/// mesh that would exceed it is voxelized coarser. With the default of 512, the bricks of a
/// typical model are well within the budget.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoxelResolution(pub u32);

impl Default for VoxelResolution {
    fn default() -> Self {
        Self(512)
    }
}

/// The most memory that a mesh's field may use for bricks, the fine voxels near its surface, in
/// bytes. If the bricks of a mesh or of its steps would exceed this, the mesh is voxelized again
/// with coarser voxels, as coarse as necessary, and gets a [`Coarsened`] that says so. If the
/// budget changes, meshes with a pipeline are fitted again. Other meshes use it the next time
/// they are voxelized.
///
/// The default is 256 MiB, or about 180,000 bricks. Most graphics cards can spare more:
/// [`Self::of_card`] says how much.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrickBudget(pub u64);

impl Default for BrickBudget {
    fn default() -> Self {
        Self(256 << 20)
    }
}

impl BrickBudget {
    /// The budget for the graphics card of `adapter`. This is the default if the card does not say
    /// how much memory it has, as in a browser, and never less than that.
    ///
    /// While a mesh is voxelized and its steps run, there are several fields at once, with
    /// everything that is needed to make them. At its peak, this was measured to take up to ten
    /// times as much as the bricks of one field. A twelfth of the card's memory therefore leaves
    /// some of it for other programs. A card that shares the computer's memory gets half of that,
    /// because all programs need that memory.
    pub fn of_card(adapter: &RenderAdapter) -> Self {
        let default = Self::default();
        card_memory(adapter).map_or(default, |memory| {
            let part = if memory.is_shared { 24 } else { 12 };
            Self((memory.bytes / part).max(default.0))
        })
    }

    /// The finest resolution at which a model usually fits in this budget. A model with a large
    /// surface for its size, such as a lattice, only fits at a coarser one.
    pub fn usual_resolution(self) -> u32 {
        // The bricks that cover the six sides of a cube in two layers, at a resolution of 1.
        let bricks = 6.0 * 2.0 / f64::from(BRICK).powi(2);
        (f64::from(self.bricks()) / bricks).sqrt() as u32
    }

    /// The most bricks that fit in this budget.
    pub fn bricks(self) -> u32 {
        (self.0 / BRICK_BYTES).min(u64::from(u32::MAX)) as u32
    }
}

/// The most bricks that a field may take. This is limited by the [`BrickBudget`] and by the
/// GPU's largest pool, and is at least one.
#[derive(SystemParam)]
pub(crate) struct BrickLimit<'w> {
    budget: Res<'w, BrickBudget>,
    device: Option<Res<'w, RenderDevice>>,
}

impl BrickLimit<'_> {
    pub(crate) fn most(&self) -> u32 {
        let gpu = self.device.as_ref().map_or(u32::MAX, |device| {
            SparseSdf::most_bricks(device.wgpu_device())
        });
        self.budget.bricks().min(gpu).max(1)
    }

    /// The GPU's device, if there is one in the main world.
    pub(crate) fn device(&self) -> Option<&RenderDevice> {
        self.device.as_deref()
    }
}

/// Whether a field for `grid` fits the GPU's buffers (see [`SparseSdf::fits`]). Without a GPU,
/// every grid does.
pub(crate) fn fits_gpu(device: Option<&RenderDevice>, grid: &SdfGrid) -> bool {
    device.is_none_or(|device| SparseSdf::fits(device.wgpu_device(), grid))
}

/// The size of a brick in bytes. Its voxels are half floats.
pub const BRICK_BYTES: u64 = distill_gpu::BRICK_VOXELS as u64 * 2;

/// Says that a model has larger voxels than the user asked for, because it would not fit in the
/// [`BrickBudget`] or on the GPU otherwise. The app shows a notice about this.
///
/// An entity gets this when its mesh or its steps took too many bricks at the [`VoxelResolution`].
/// It is removed once they fit again.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coarsened {
    /// The resolution at which the mesh is voxelized.
    pub resolution: u32,
    /// How many bricks it took at the previous resolution.
    pub bricks: u32,
    /// How many bricks it was allowed.
    pub most: u32,
}

impl Coarsened {
    /// The resolution at which to voxelize an entity, given [`VoxelResolution`].
    pub fn resolution(coarsened: Option<&Self>, resolution: VoxelResolution) -> u32 {
        coarsened.map_or(resolution.0, |coarsened| {
            coarsened.resolution.min(resolution.0)
        })
    }

    /// The resolution at which a field fits in `most` bricks, if it took `bricks` at
    /// `resolution`. This is always coarser: see [`Self::finest`].
    pub fn refit(resolution: u32, bricks: u32, most: u32, deep: f32) -> u32 {
        Self::finest(resolution, bricks, most, deep).clamp(1, resolution.saturating_sub(1).max(1))
    }

    /// The finest resolution at which a field fits in `most` bricks, if it took `bricks` at
    /// `resolution`. `deep` says how many cells its band is deeper than the surface's.
    ///
    /// Bricks cover the surface, so their number grows with the square of the resolution. If a
    /// band has a fixed depth in model units, it is also more cells deep at a finer resolution,
    /// so its bricks grow with the cube. The result is slightly lower than necessary, so that a
    /// single change is enough.
    pub fn finest(resolution: u32, bricks: u32, most: u32, deep: f32) -> u32 {
        // The thickness of the surface's band, in cells.
        const SURFACE: f64 = 2.0;
        let deep = f64::from(deep.max(0.0));
        let grows = |scale: f64| scale * scale * (SURFACE + deep * scale) / (SURFACE + deep);
        let wanted = f64::from(most) / f64::from(bricks.max(1));
        // The answer lies between the square root and 1, because the band makes the number of
        // bricks change faster than the square of the resolution.
        let (mut low, mut high) = (wanted.sqrt().min(1.0), wanted.sqrt().max(1.0));
        for _ in 0..64 {
            let middle = (low + high) / 2.0;
            if grows(middle) > wanted {
                high = middle;
            } else {
                low = middle;
            }
        }
        ((f64::from(resolution) * low * 0.95) as u32).max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_larger_budget_is_for_a_finer_grid() {
        let usual = |mib: u64| BrickBudget(mib << 20).usual_resolution();
        assert_eq!([256, 1024, 2048].map(usual), [990, 1981, 2802]);
    }

    #[test]
    fn meshes_are_voxelized_at_512_unless_set() {
        assert_eq!(VoxelResolution::default(), VoxelResolution(512));
    }

    #[test]
    fn the_budget_holds_about_180_000_bricks() {
        assert_eq!(BrickBudget::default().bricks(), 184_112);
    }

    /// For a band much deeper than the surface's, the number of bricks grows almost with the
    /// cube of the resolution. It therefore needs less coarsening than the square would suggest.
    #[test]
    fn coarsening_fits_a_deep_band_as_nearly_the_cube_of_the_resolution() {
        let square = Coarsened::refit(512, 400_000, 100_000, 0.0);
        let deep = Coarsened::refit(512, 400_000, 100_000, 40.0);
        // This is slightly below the cube root of a quarter.
        assert!((295..=310).contains(&deep), "{deep}");
        assert!(deep > square, "{deep} against {square}");
        // Each of these fits: the estimated number of bricks is within the budget.
        let scale = f64::from(deep) / 512.0;
        let estimate = 400_000.0 * scale * scale * (2.0 + 40.0 * scale) / 42.0;
        assert!(estimate <= 100_000.0, "{estimate}");
    }

    #[test]
    fn coarsening_fits_the_bricks_as_the_square_of_the_resolution() {
        // With four times the allowed bricks, this is slightly below half the resolution.
        assert_eq!(Coarsened::refit(512, 400_000, 100_000, 0.0), 243);
        // With just one brick too many, it is still coarser.
        assert_eq!(Coarsened::refit(512, 100_001, 100_000, 0.0), 486);
        assert_eq!(Coarsened::refit(2, 9, 1, 0.0), 1);
        let coarsened = Coarsened {
            resolution: 243,
            bricks: 400_000,
            most: 100_000,
        };
        assert_eq!(
            Coarsened::resolution(Some(&coarsened), VoxelResolution(512)),
            243
        );
        // If a coarser resolution has been set since, that one is used.
        assert_eq!(
            Coarsened::resolution(Some(&coarsened), VoxelResolution(128)),
            128
        );
        assert_eq!(Coarsened::resolution(None, VoxelResolution(512)), 512);
    }
}

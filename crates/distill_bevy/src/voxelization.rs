//! Voxelizing: the grid each mesh is sampled on, and the voxelizer run in the render
//! world into a sparse field.

use bevy::{ecs::system::SystemParam, prelude::*, render::renderer::RenderDevice};
use distill_gpu::SparseSdf;

mod gpu_voxelize;
mod room;

pub use gpu_voxelize::VoxelizedSdf;
pub(crate) use gpu_voxelize::extend_voxelized;
pub(crate) use room::free_reach;
pub use room::{GridRoom, Sides};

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

/// How many voxels every mesh's grid has: as many as a cube this many voxels a side, spent
/// on the box around the mesh and the room its steps need. Changing it affects meshes
/// voxelized afterwards.
///
/// One budget for every mesh until it is chosen per mesh, from its size and finest features.
/// Fields keep fine voxels only near the surface, so what a resolution costs is its bricks,
/// which go with its square, and the [`BrickBudget`] bounds them: past it a mesh is
/// voxelized coarser. The default, 512, fits a typical model's bricks well inside the
/// budget.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoxelResolution(pub u32);

impl Default for VoxelResolution {
    fn default() -> Self {
        Self(512)
    }
}

/// The most memory a mesh's field may spend on bricks, the fine voxels near its surface, in
/// bytes. A mesh whose bricks, or whose steps' bricks, would pass it is voxelized again on
/// coarser voxels, as far as it needs, and keeps a [`Coarsened`] saying so. Changing it affects meshes voxelized
/// afterwards.
///
/// The default, 256 MiB, about 180,000 bricks, is a start rather than measured: a pipeline
/// holds about four fields, so about 1 GiB, what an 8 GB machine can spare. A GPU with more
/// memory can be given more.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrickBudget(pub u64);

impl Default for BrickBudget {
    fn default() -> Self {
        Self(256 << 20)
    }
}

impl BrickBudget {
    /// The most bricks it holds.
    pub fn bricks(self) -> u32 {
        (self.0 / BRICK_BYTES).min(u64::from(u32::MAX)) as u32
    }
}

/// The most bricks a field may take: as many as the [`BrickBudget`] and the GPU's largest
/// pool hold, and at least one.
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

    /// The GPU's device, in the main world, if there is one.
    pub(crate) fn device(&self) -> Option<&RenderDevice> {
        self.device.as_deref()
    }
}

/// Bytes a brick takes: its voxels, as half floats.
pub const BRICK_BYTES: u64 = distill_gpu::BRICK_VOXELS as u64 * 2;

/// On an entity whose mesh, or the steps run on it, took more bricks than the
/// [`BrickBudget`] or the GPU allow at [`VoxelResolution`]: the resolution it is voxelized
/// at instead, as it last needed. It goes once its steps' bricks would fit at
/// [`VoxelResolution`] again.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coarsened {
    /// The resolution its mesh is voxelized at.
    pub resolution: u32,
    /// The bricks it took at the resolution before, and the most it could have.
    pub bricks: u32,
    pub most: u32,
}

impl Coarsened {
    /// The resolution an entity is voxelized at, given [`VoxelResolution`].
    pub fn resolution(coarsened: Option<&Self>, resolution: VoxelResolution) -> u32 {
        coarsened.map_or(resolution.0, |coarsened| {
            coarsened.resolution.min(resolution.0)
        })
    }

    /// The resolution at which `bricks`, taken at `resolution`, fit in `most`, and always
    /// coarser.
    pub fn refit(resolution: u32, bricks: u32, most: u32) -> u32 {
        Self::finest(resolution, bricks, most).clamp(1, resolution.saturating_sub(1).max(1))
    }

    /// The finest resolution at which `bricks`, taken at `resolution`, fit in `most`:
    /// bricks cover the surface, so they go as the square of the resolution. A little
    /// under, so that one change is enough.
    pub fn finest(resolution: u32, bricks: u32, most: u32) -> u32 {
        let scale = (f64::from(most) / f64::from(bricks.max(1))).sqrt() * 0.95;
        ((f64::from(resolution) * scale) as u32).max(1)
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
    fn meshes_are_voxelized_at_512_unless_set() {
        assert_eq!(VoxelResolution::default(), VoxelResolution(512));
    }

    #[test]
    fn the_budget_holds_about_180_000_bricks() {
        assert_eq!(BrickBudget::default().bricks(), 184_112);
    }

    #[test]
    fn coarsening_fits_the_bricks_as_the_square_of_the_resolution() {
        // Four times the bricks allowed: half the resolution, a little under.
        assert_eq!(Coarsened::refit(512, 400_000, 100_000), 243);
        // Just over: still coarser.
        assert_eq!(Coarsened::refit(512, 100_001, 100_000), 486);
        assert_eq!(Coarsened::refit(2, 9, 1), 1);
        let coarsened = Coarsened {
            resolution: 243,
            bricks: 400_000,
            most: 100_000,
        };
        assert_eq!(
            Coarsened::resolution(Some(&coarsened), VoxelResolution(512)),
            243
        );
        // Set coarser since, the resolution wins.
        assert_eq!(
            Coarsened::resolution(Some(&coarsened), VoxelResolution(128)),
            128
        );
        assert_eq!(Coarsened::resolution(None, VoxelResolution(512)), 512);
    }
}

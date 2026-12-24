//! The grid a mesh is voxelized on, fitted to its bounds and the room around them.

use distill_core::{Aabb, GridError, MAX_AXIS_VOXELS, SdfGrid};

use super::Sides;

/// Voxels between the room left around the mesh and the grid's faces, along the longest
/// axis, so a surface at the edge of that room stays inside the grid.
const EDGE_MARGIN: u32 = 4;
/// How many voxels each side's room keeps the solid from the grid's face, so that the
/// surface around it, and the values just outside it, are in the grid.
const CLEAR_VOXELS: f32 = 2.0;
/// The most voxels a grid grown by its room has, as a multiple of those its resolution
/// stands for: a field's coarse grid takes memory, and every step time, for all of it. At
/// 512, a field takes about 34 MB for it besides its bricks.
const MOST_GROWN: u64 = 8;

/// The grid to voxelize a mesh on.
pub(super) struct FittedGrid {
    pub(super) grid: SdfGrid,
    /// The resolution its voxels are of.
    pub(super) resolution: u32,
    /// The finest resolution its room and the GPU allow.
    pub(super) finest: u32,
}

impl FittedGrid {
    /// The grid for a mesh with bounds `mesh` and `room` around it: at `resolution`, or
    /// `coarsened` if its bricks need it coarser than its size does, and one that `fits`.
    pub(super) fn new(
        mesh: &Aabb,
        room: &Sides,
        resolution: u32,
        coarsened: u32,
        fits: impl Fn(&SdfGrid) -> bool,
    ) -> Result<Self, GridError> {
        let (grid, finest) = roomy_grid(mesh, room, resolution, resolution, &fits)?;
        let (grid, resolution) = if coarsened < finest {
            roomy_grid(mesh, room, resolution, coarsened, &fits)?
        } else {
            (grid, finest)
        };
        Ok(Self {
            grid,
            resolution,
            finest,
        })
    }
}

/// The grid to voxelize a mesh with bounds `mesh` on, with `room` around it, and the
/// resolution its voxels are of. They are as fine as the mesh alone has at `resolution`,
/// or at `from` if coarser, however much room there is, which adds whole cells around them:
/// so a mesh voxelized again for other room keeps its voxels where they were, and its
/// detail. A grid that would have more than [`MOST_GROWN`] times the voxels `resolution`
/// stands for, or that `fits` refuses, has coarser ones, unless the mesh takes no coarser
/// grid.
fn roomy_grid(
    mesh: &Aabb,
    room: &Sides,
    resolution: u32,
    from: u32,
    fits: impl Fn(&SdfGrid) -> bool,
) -> Result<(SdfGrid, u32), GridError> {
    let most = MOST_GROWN * u64::from(resolution).pow(3);
    let voxels = |grid: &SdfGrid| grid.resolution.as_u64vec3().element_product();
    let mut at = from.min(resolution);
    // The coarsest that can be used, if larger than it should be.
    let mut large = None;
    loop {
        let grid = match SdfGrid::fit(mesh, at, EDGE_MARGIN) {
            Ok(grid) => grid.grown(room.low, room.high),
            Err(error) => return large.ok_or(error),
        };
        if grid.resolution.max_element() <= MAX_AXIS_VOXELS && fits(&grid) {
            if voxels(&grid) <= most {
                return Ok((grid, at));
            }
            large = Some((grid, at));
        }
        // By steps, so rooms of about the same size share their voxels.
        at = at * 15 / 16;
    }
}

/// How far a result may reach past `mesh`, the mesh's bounds, on a grid of about
/// `resolution`³ voxels with no room, and stay more than [`CLEAR_VOXELS`] from the grid's
/// faces: the margin [`SdfGrid::fit`] leaves, less that many voxels and one more. Reach up
/// to that needs no room.
pub(crate) fn free_reach(mesh: &Aabb, resolution: u32) -> f32 {
    let (Some(margin), Ok(grid)) = (
        SdfGrid::margin_width(mesh, resolution, EDGE_MARGIN),
        SdfGrid::fit(mesh, resolution, EDGE_MARGIN),
    ) else {
        return 0.0;
    };
    (margin - (CLEAR_VOXELS + 1.0) * grid.voxel_size).max(0.0)
}

/// How far a value interpolated from its cell's corners can be off on the grid a mesh with
/// bounds `mesh` is voxelized on at about `resolution`, with no room: what a rough look
/// nudges each value a step reads by to see whether its result depends on it, as a run
/// there does (see [`distill_gpu::interpolation_error`]). Much room can make the voxels
/// coarser, and a run checks against its own grid. `None` for a mesh with no size.
pub(crate) fn expected_interpolation_error(mesh: &Aabb, resolution: u32) -> Option<f32> {
    SdfGrid::fit(mesh, resolution, EDGE_MARGIN)
        .ok()
        .map(|grid| distill_gpu::interpolation_error(&grid))
}

#[cfg(test)]
mod tests {
    use bevy::math::Vec3;

    use super::*;

    /// Room adds voxels around the mesh's own, which stay as fine and where they were, until
    /// the grid would have too many.
    #[test]
    fn room_costs_no_detail_until_the_grid_is_too_large() {
        let mesh = Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0));
        let grid = |room, resolution| {
            roomy_grid(&mesh, &Sides::splat(room), resolution, resolution, |_| true).unwrap()
        };
        let (alone, at) = grid(0.0, 512);
        assert_eq!(at, 512);
        assert_eq!(alone, SdfGrid::fit(&mesh, 512, EDGE_MARGIN).unwrap());
        for room in [0.125, 0.5, 0.9] {
            let (roomy, at) = grid(room, 512);
            assert_eq!(at, 512, "{room}");
            assert!(roomy.cells_from(&alone).is_some(), "{room}");
            assert!(roomy.bounds().max.min_element() >= 1.0 + room, "{room}");
        }
        // All the room a side may have, twice the mesh each way: 125 times the voxels.
        let (most, at) = grid(4.0, 512);
        assert!(at < 512);
        assert!(most.voxel_size > alone.voxel_size);
        assert!(most.bounds().max.min_element() >= 5.0);
        let voxels = most.resolution.as_u64vec3().element_product();
        assert!(voxels <= MOST_GROWN * 512u64.pow(3), "{voxels}");
        // Coarsened a little further for its bricks, it loses no more to the same room.
        let from = at - 10;
        let room = Sides::splat(4.0);
        let (_, coarsened) = roomy_grid(&mesh, &room, 512, from, |_| true).unwrap();
        assert_eq!(coarsened, from);
        // Too coarse to go coarser: the room is held all the same.
        assert!(grid(4.0, 12).0.bounds().max.min_element() >= 5.0);
    }

    #[test]
    fn a_grid_the_gpu_refuses_is_coarser() {
        let mesh = Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0));
        let small = |grid: &SdfGrid| grid.resolution.max_element() <= 300;
        let (grid, at) = roomy_grid(&mesh, &Sides::ZERO, 512, 512, small).unwrap();
        assert!(small(&grid) && at < 512, "{grid:?} at {at}");
        assert!(roomy_grid(&mesh, &Sides::ZERO, 512, 512, |_| false).is_err());
    }

    #[test]
    fn the_free_reach_leaves_the_result_clear_of_the_faces() {
        // A box as long, wide and deep as the example cow.
        let mesh = Aabb::new(Vec3::ZERO, Vec3::new(10.4, 6.4, 3.4));
        let free = free_reach(&mesh, 256);
        let grid = SdfGrid::fit(&mesh, 256, EDGE_MARGIN).unwrap();
        // The surface pushed out that far is still more than the check's voxels from
        // every face, and the reach is several voxels.
        let clear = (grid.bounds().max - mesh.max).min(mesh.min - grid.bounds().min);
        assert!(
            clear.min_element() - free > CLEAR_VOXELS * grid.voxel_size,
            "{clear} for a free reach of {free}"
        );
        assert!(free > 3.0 * grid.voxel_size, "{free}");
    }
}

//! The grid on which a mesh is voxelized, fitted to the mesh's bounds and the room around them.

use distill_core::{Aabb, GridError, MAX_AXIS_VOXELS, SdfGrid};

use super::Sides;

/// The number of voxels between the room around the mesh and the grid's faces, along the longest
/// axis. They keep a surface at the edge of that room inside the grid.
const EDGE_MARGIN: u32 = 4;
/// How many voxels the room on each side keeps between the solid and the grid's face, so that
/// the surface and the values just outside it are in the grid.
const CLEAR_VOXELS: f32 = 2.0;
/// The most voxels that a grid may have after room has been added, as a multiple of the number
/// that its resolution stands for. A field's coarse grid uses memory for the whole grid, and
/// every step takes time for all of it. At a resolution of 512, that is about 34 MB for each
/// field, in addition to its bricks.
const MOST_GROWN: u64 = 8;

/// The grid on which to voxelize a mesh.
pub(crate) struct FittedGrid {
    pub(crate) grid: SdfGrid,
    /// The resolution that its voxel size belongs to.
    pub(crate) resolution: u32,
    /// The finest resolution that the room and the GPU allow.
    pub(crate) finest: u32,
}

impl FittedGrid {
    /// The grid for a mesh with the bounds `mesh` and `room` around it, for which `fits` returns
    /// true. It has the given `resolution`, or that of `coarsened`, if the bricks need a coarser
    /// grid than the size does.
    pub(crate) fn new(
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

/// The grid for a mesh with the bounds `mesh` and `room` around it, and the resolution that its
/// voxel size belongs to.
///
/// The voxels are as fine as for the mesh alone at `resolution`, or at `from` if that is
/// coarser. The room does not change this, because it only adds whole cells around the mesh. A
/// mesh that is voxelized again with different room therefore keeps its voxels in the same
/// places, and keeps its detail. The voxels only get coarser if the grid would have more than
/// [`MOST_GROWN`] times the voxels that `resolution` stands for, or if `fits` refuses it. They
/// do not get coarser than the mesh allows.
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
    // The coarsest grid that can be used, even if it is larger than it should be.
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
        // Go in steps, so that rooms of similar size have the same voxels.
        at = at * 15 / 16;
    }
}

/// How far a result may reach past the mesh's bounds, `mesh`, before it needs any room. On a
/// grid of about `resolution`³ voxels without room, it then still stays more than
/// [`CLEAR_VOXELS`] away from the grid's faces. This is the margin that [`SdfGrid::fit`] leaves,
/// minus that many voxels and one more.
pub(crate) fn free_reach(mesh: &Aabb, resolution: u32) -> f32 {
    let (Some(margin), Ok(grid)) = (
        SdfGrid::margin_width(mesh, resolution, EDGE_MARGIN),
        SdfGrid::fit(mesh, resolution, EDGE_MARGIN),
    ) else {
        return 0.0;
    };
    (margin - (CLEAR_VOXELS + 1.0) * grid.voxel_size).max(0.0)
}

/// How wrong a value can be that is interpolated from the corners of its cell, on the grid for a
/// mesh with the bounds `mesh` at about `resolution`, without room. A rough look moves each
/// value that a step reads by this much, to see whether the result depends on it, as a run on
/// that grid does (see [`distill_gpu::interpolation_error`]). A lot of room can make the voxels
/// coarser, but a run then checks against its own grid. Returns `None` for a mesh with no size.
pub(crate) fn expected_interpolation_error(mesh: &Aabb, resolution: u32) -> Option<f32> {
    SdfGrid::fit(mesh, resolution, EDGE_MARGIN)
        .ok()
        .map(|grid| distill_gpu::interpolation_error(&grid))
}

#[cfg(test)]
mod tests {
    use bevy::math::Vec3;

    use super::*;

    /// Room adds voxels around those of the mesh, which stay just as fine and in the same
    /// places, until the grid would have too many.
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
        // This is the most room that a side can have, twice the mesh on each side, which gives
        // 125 times the voxels.
        let (most, at) = grid(4.0, 512);
        assert!(at < 512);
        assert!(most.voxel_size > alone.voxel_size);
        assert!(most.bounds().max.min_element() >= 5.0);
        let voxels = most.resolution.as_u64vec3().element_product();
        assert!(voxels <= MOST_GROWN * 512u64.pow(3), "{voxels}");
        // If the mesh is coarsened slightly more for its bricks, the same room does not make it
        // any coarser.
        let from = at - 10;
        let room = Sides::splat(4.0);
        let (_, coarsened) = roomy_grid(&mesh, &room, 512, from, |_| true).unwrap();
        assert_eq!(coarsened, from);
        // This cannot get any coarser, but the grid still contains the room.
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
        // A box with the same length, width and depth as the example cow.
        let mesh = Aabb::new(Vec3::ZERO, Vec3::new(10.4, 6.4, 3.4));
        let free = free_reach(&mesh, 256);
        let grid = SdfGrid::fit(&mesh, 256, EDGE_MARGIN).unwrap();
        // If the surface is pushed out that far, it is still further from every face than the
        // check's number of voxels. The reach is several voxels.
        let clear = (grid.bounds().max - mesh.max).min(mesh.min - grid.bounds().min);
        assert!(
            clear.min_element() - free > CLEAR_VOXELS * grid.voxel_size,
            "{clear} for a free reach of {free}"
        );
        assert!(free > 3.0 * grid.voxel_size, "{free}");
    }
}

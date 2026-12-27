//! The grids for the rough look at how far the steps' result reaches, and for the closer look
//! after it. Also combines what the two looks found. See `room` for when they are made.

use bevy::prelude::*;
use distill_core::{Aabb, BRICK, SdfGrid};
use distill_gpu::CornerExtent;

use super::{Sides, room::MAX_ROOM};

/// The distance between the corners of a rough look, as a fraction of the mesh's longest side.
/// This is half of `room::ROOM_STEP`. It is cheap, taking about 12 ms of GPU time for the
/// example cow, and what it misses of a curve's bulge is only a small part of a step.
const ROUGH_SPACING: f32 = 1.0 / 32.0;
/// How many times closer together the corners of a closer look are.
const CLOSER: f32 = 4.0;
/// The most cells for a closer look. This is about as many as a rough look at a cube has. If a
/// result is many times larger than the mesh, more cells would delay the run without gaining
/// much.
const MOST_CLOSER_CELLS: u64 = 1 << 22;

/// The grid for a rough look at the result for a mesh with the bounds `mesh`. It covers the
/// largest box that the grid may take, which is the mesh with [`MAX_ROOM`] on every side. The
/// corners of its cells are [`ROUGH_SPACING`] of the mesh's longest side apart, or further if
/// `fits` refuses such a fine grid. Returns `None` for a mesh with no size.
pub(crate) fn rough_grid(mesh: &Aabb, fits: impl Fn(&SdfGrid) -> bool) -> Option<SdfGrid> {
    let longest = (mesh.max - mesh.min).max_element();
    if !(longest > 0.0 && longest.is_finite()) {
        return None;
    }
    let bounds = Sides::splat(MAX_ROOM * longest).around(mesh);
    let mut voxel_size = ROUGH_SPACING * longest / BRICK as f32;
    loop {
        let grid = SdfGrid {
            min: bounds.min,
            voxel_size,
            resolution: ((bounds.max - bounds.min) / voxel_size)
                .ceil()
                .as_uvec3()
                .max(UVec3::ONE),
        };
        if fits(&grid) {
            return Some(grid);
        }
        voxel_size *= 2.0;
    }
}

/// The grid for a closer look at a result, after a look on the grid from [`rough_grid`] found
/// `extent`. It covers the box that contains everything that was found. Its corners are
/// [`CLOSER`] times closer together, or not quite as close if the box is large. This also finds
/// parts that are thinner than the cells of the first look and can lie between their corners.
///
/// On a side where the result is cut off, the box only reaches as far as the mesh, whose bounds
/// are `mesh`. Returns `None` if the first look found nothing, or if no grid that is finer than
/// its own is small enough and `fits`.
pub(crate) fn closer_grid(
    extent: &CornerExtent,
    mesh: &Aabb,
    fits: impl Fn(&SdfGrid) -> bool,
) -> Option<SdfGrid> {
    let near = extent.near?;
    let mut reached = Sides::reached(&near, mesh);
    for face in (0..6).filter(|&face| extent.touches(face)) {
        *reached.face_mut(face) = 0.0;
    }
    let bounds = reached.around(mesh);
    let longest = (mesh.max - mesh.min).max_element();
    let size = bounds.max - bounds.min;
    // If a result is cut off on one side, all of it can lie past the mesh there.
    if size.min_element() <= 0.0 {
        return None;
    }
    let mut closer = CLOSER;
    while closer > 1.0 {
        let voxel_size = ROUGH_SPACING / closer * longest / BRICK as f32;
        let grid = SdfGrid {
            min: bounds.min,
            voxel_size,
            resolution: (size / voxel_size).ceil().as_uvec3().max(UVec3::ONE),
        };
        let cells = (grid.resolution / BRICK).as_u64vec3().element_product();
        if cells <= MOST_CLOSER_CELLS && fits(&grid) {
            return Some(grid);
        }
        closer *= 0.5;
    }
    None
}

/// Combines `result`, a look at a result, with `inputs`, looks at the inputs that must lie
/// completely in the grid. The closer look then covers the box around all of them, so that the
/// steps that need those inputs find the whole surface. On a side where an input has no end, it
/// adds nothing.
pub(crate) fn with_inputs(result: CornerExtent, inputs: &[CornerExtent]) -> CornerExtent {
    inputs.iter().fold(result, |all, input| CornerExtent {
        solid: grown(all.solid, input.solid, input),
        near: grown(all.near, input.near, input),
        ..all
    })
}

/// `found`, enlarged to contain `other`, a box that the look `by` found. It is not enlarged on
/// sides where the solid reaches the face of that look's grid. If only one of the boxes exists,
/// returns that one.
fn grown(found: Option<Aabb>, other: Option<Aabb>, by: &CornerExtent) -> Option<Aabb> {
    let (Some(mut both), Some(other)) = (found, other) else {
        return found.or(other);
    };
    for axis in 0..3 {
        if !by.touches(2 * axis) {
            both.min[axis] = both.min[axis].min(other.min[axis]);
        }
        if !by.touches(2 * axis + 1) {
            both.max[axis] = both.max[axis].max(other.max[axis]);
        }
    }
    Some(both)
}

/// Combines what two looks found: `rough`, over the largest grid, and `closer`, over the box of
/// what the first one found. In the closer look, the solid may reach a face. This only happens
/// if the field is not a distance. The solid then continues further than that look can tell, so
/// the side stays as the rough look found it, and the check of the faces after the run deals
/// with it.
pub(crate) fn both_looks(rough: CornerExtent, closer: &CornerExtent) -> CornerExtent {
    let solid = grown(rough.solid, closer.solid, closer);
    CornerExtent { solid, ..rough }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a rough look finds for a result that fills `solid` and whose lowest corner value on
    /// each face is `lowest`.
    fn rough_look(lowest: [f32; 6], solid: Option<Aabb>) -> CornerExtent {
        CornerExtent {
            lowest,
            solid,
            near: solid,
        }
    }

    /// A closer look covers the box near which a surface was found, but reaches no further than
    /// the mesh on a side where the result is cut off. What it finds is added to what the first
    /// look found.
    #[test]
    fn a_closer_look_adds_what_the_first_missed() {
        let mesh = Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0));
        let near = Aabb::new(Vec3::splat(-1.25), Vec3::new(1.25, 1.5, 1.25));
        let rough = CornerExtent {
            near: Some(near),
            ..rough_look([-1.0, 1.0, 1.0, 1.0, 1.0, 1.0], Some(mesh))
        };
        let grid = closer_grid(&rough, &mesh, |_| true).unwrap();
        let bounds = grid.bounds();
        assert_eq!(bounds.min, Vec3::new(-1.0, -1.25, -1.25));
        assert!((bounds.max - near.max).abs().max_element() < 2.0 * grid.voxel_size);
        assert_eq!(grid.voxel_size, 2.0 / 128.0 / BRICK as f32);
        assert!(closer_grid(&rough, &mesh, |_| false).is_none());
        // For a large box, the corners are not quite as close together.
        let large = CornerExtent {
            near: Some(Aabb::new(Vec3::splat(-2.5), Vec3::splat(2.5))),
            ..rough_look([1.0; 6], Some(mesh))
        };
        let grid = closer_grid(&large, &mesh, |_| true).unwrap();
        assert_eq!(grid.voxel_size, 2.0 / 64.0 / BRICK as f32);

        let spike = Aabb::new(Vec3::splat(0.9), Vec3::new(0.95, 1.8, 0.95));
        let both = both_looks(rough, &rough_look([1.0; 6], Some(spike)));
        assert_eq!(
            both.solid,
            Some(Aabb::new(mesh.min, Vec3::new(1.0, 1.8, 1.0)))
        );
        assert_eq!(both.lowest, rough.lowest);
        // The solid reaches the top of the closer look's box, so the look says nothing about how
        // far it goes.
        let endless = rough_look([1.0, 1.0, 1.0, -1.0, 1.0, 1.0], Some(spike));
        assert_eq!(both_looks(rough, &endless).solid, Some(mesh));
    }

    #[test]
    fn a_rough_look_goes_over_the_largest_box_the_grid_may_take() {
        let mesh = Aabb::new(Vec3::ZERO, Vec3::new(16.0, 8.0, 4.0));
        let grid = rough_grid(&mesh, |_| true).unwrap();
        let bounds = grid.bounds();
        assert!(bounds.min.cmple(Vec3::splat(-32.0)).all(), "{bounds:?}");
        assert!(
            bounds.max.cmpge(Vec3::new(48.0, 40.0, 36.0)).all(),
            "{bounds:?}"
        );
        // The corners are 1/32 of the longest side apart.
        assert_eq!(grid.voxel_size * BRICK as f32, 0.5);
        // If the finest grid is refused, it gets coarser.
        let coarse = rough_grid(&mesh, |grid| grid.voxel_size >= 0.2).unwrap();
        assert_eq!(coarse.voxel_size, 0.25);
        assert!(rough_grid(&Aabb::new(Vec3::ONE, Vec3::ONE), |_| true).is_none());
    }
}

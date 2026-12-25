//! The grids a rough look at where the steps' result reaches goes over, and what it and the
//! closer look after it found together. See `room` for when they are made.

use bevy::prelude::*;
use distill_core::{Aabb, BRICK, SdfGrid};
use distill_gpu::CornerExtent;

use super::{Sides, room::MAX_ROOM};

/// How far apart the corners of a rough look are, as a fraction of the mesh's longest
/// side: half of `room::ROOM_STEP`, so it costs little (on the example cow, about 12 ms of
/// GPU time), and what it misses of a curve's bulge is a small part of a step.
const ROUGH_SPACING: f32 = 1.0 / 32.0;
/// How many times closer together the corners of a closer look are.
const CLOSER: f32 = 4.0;
/// The most cells a closer look goes over, about as many as a rough look at a cube does:
/// more, for a result many times the mesh's size, would hold up the run for little.
const MOST_CLOSER_CELLS: u64 = 1 << 22;

/// The grid a rough look at the result for a mesh with bounds `mesh` goes over: the
/// largest box the grid may take, the mesh with [`MAX_ROOM`] on every side, its cells'
/// corners [`ROUGH_SPACING`] of the mesh's longest side apart, or coarser where `fits`
/// refuses a grid that fine. `None` for a mesh with no size.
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

/// The grid of a closer look at a result, after one on the grid [`rough_grid`] gave found
/// `extent`: over the box anything of it lies in, its corners [`CLOSER`] times closer
/// together, or fewer over a large box, so a part thinner than the first look's cells,
/// which can lie between their corners, is found too. On a side the result is cut off at,
/// only as far as the mesh, whose bounds are `mesh`. `None` if the first look found
/// nothing, or where no grid finer than its own is small enough or `fits`.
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
    // A result cut off on one side can lie wholly past the mesh there.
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

/// What `result`, a look at a result, finds together with `inputs`, looks at each step's
/// input the grid must hold all of: a closer look goes over the box of both, so those steps
/// find in it the surface they need. An input adds nothing on a side it is unbounded on.
pub(crate) fn with_inputs(result: CornerExtent, inputs: &[CornerExtent]) -> CornerExtent {
    inputs.iter().fold(result, |all, input| CornerExtent {
        solid: grown(all.solid, input.solid, input),
        near: grown(all.near, input.near, input),
        ..all
    })
}

/// `found` grown to hold `other`, a box the look `by` found, but on sides whose faces the
/// solid reaches there; or whichever of them there is.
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

/// What two looks found together: `rough`, over the largest grid, and `closer`, over the
/// box of what it found. A side whose face the solid reaches in the closer look, as only a
/// field that is no distance has it, goes on for longer than that look can tell: it is
/// left as the rough one found it, for the check of the faces after the run.
pub(crate) fn both_looks(rough: CornerExtent, closer: &CornerExtent) -> CornerExtent {
    let solid = grown(rough.solid, closer.solid, closer);
    CornerExtent { solid, ..rough }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a rough look finds of a result whose lowest corner value on each face is
    /// `lowest` and which fills `solid`.
    fn rough_look(lowest: [f32; 6], solid: Option<Aabb>) -> CornerExtent {
        CornerExtent {
            lowest,
            solid,
            near: solid,
        }
    }

    /// A closer look goes over the box a surface was found near, but no further than the mesh
    /// on a side the result is cut off at, and what it finds adds to the first look's.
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
        // Over a large box, less close.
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
        // Reaching the top of the closer look's box, it says nothing of how far it goes.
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
        // Corners a 32nd of the longest side apart.
        assert_eq!(grid.voxel_size * BRICK as f32, 0.5);
        // Coarser where the finest is refused.
        let coarse = rough_grid(&mesh, |grid| grid.voxel_size >= 0.2).unwrap();
        assert_eq!(coarse.voxel_size, 0.25);
        assert!(rough_grid(&Aabb::new(Vec3::ONE, Vec3::ONE), |_| true).is_none());
    }
}

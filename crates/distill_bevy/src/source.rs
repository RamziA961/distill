//! What an entity's field starts from, before its pipeline's steps: a mesh, or nothing.

use bevy::prelude::*;
use distill_core::{Aabb, Bvh};

/// What an entity's field starts from. A mesh's is built by [`crate::BvhPlugin`]; a blank
/// one is put on the entity in its place.
#[derive(Component, Clone, Debug)]
pub enum FieldSource {
    /// A mesh, by the BVH over its triangles.
    Mesh(Bvh),
    /// Nothing: a field with no surface, for steps to add shapes to.
    Blank(WorkBox),
}

impl FieldSource {
    /// The box the grid is fitted to, and room is measured against, in model units.
    pub fn bounds(&self) -> Aabb {
        match self {
            Self::Mesh(bvh) => bvh.bounds(),
            Self::Blank(work_box) => work_box.bounds(),
        }
    }
}

/// The cube about the origin that a blank object is worked on in, by its side in model
/// units. It stands in for a mesh's bounds, so it sets the voxels' size; like them, steps
/// can reach past it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkBox(f32);

/// The distance a blank field is everywhere, in sides of its work box. The largest grid, with
/// all the room it may have, is 5 sides across, so no shape in it is this far from any point
/// of it. Finite, as steps that blend compute with it, and no larger, as adding a small
/// distance to a huge one would round it away.
const BLANK_DISTANCE: f32 = 10.0;

impl WorkBox {
    /// The smallest and largest side a work box may have.
    pub const SIDES: std::ops::RangeInclusive<f32> = 1e-3..=1e6;

    /// A work box `side` model units a side, or `None` if that is not within
    /// [`Self::SIDES`].
    pub fn new(side: f32) -> Option<Self> {
        Self::SIDES.contains(&side).then_some(Self(side))
    }

    /// Its side, in model units.
    pub fn side(self) -> f32 {
        self.0
    }

    pub fn bounds(self) -> Aabb {
        let half = Vec3::splat(self.0 / 2.0);
        Aabb::new(-half, half)
    }

    /// The distance a blank field in it is everywhere, in model units.
    pub(crate) fn blank_distance(self) -> f32 {
        BLANK_DISTANCE * self.0
    }
}

impl Default for WorkBox {
    /// Two model units a side.
    fn default() -> Self {
        Self(2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_work_box_is_a_cube_about_the_origin() {
        let bounds = WorkBox::new(3.0).unwrap().bounds();
        assert_eq!(
            (bounds.min, bounds.max),
            (Vec3::splat(-1.5), Vec3::splat(1.5))
        );
    }

    #[test]
    fn a_work_box_has_a_size() {
        for side in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(WorkBox::new(side), None, "{side}");
        }
    }
}

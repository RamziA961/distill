//! The space in which an object with no mesh is modelled.

use glam::Vec3;

use crate::Aabb;

/// The space in which an object with no mesh is modelled: a cube around the origin.
///
/// A grid is usually fitted around the mesh. Without one, this says how large the grid should be,
/// and so how small its voxels are. The user chooses its size. As with a mesh, steps can add shapes
/// that reach past it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkBox(f32);

/// A work box cannot have this side.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
#[error(
    "the work box's size, {0}, must be from {min} to {max}",
    min = WorkBox::SIDES.start(),
    max = WorkBox::SIDES.end()
)]
pub struct WorkBoxError(f32);

/// The distance that a blank field has everywhere, in multiples of the work box's side. The
/// largest grid, with all the room it may have, is 5 sides across, so no shape in it is ever
/// this far from a point in it.
///
/// The distance is finite because steps that blend compute with it. It is no larger than this
/// because adding a small distance to a huge one would round the small one away.
const BLANK_DISTANCE: f32 = 10.0;

impl WorkBox {
    /// The smallest and the largest side that a work box may have.
    pub const SIDES: std::ops::RangeInclusive<f32> = 1e-3..=1e6;

    /// A work box with sides of `side` model units, which must be within [`Self::SIDES`].
    pub fn new(side: f32) -> Result<Self, WorkBoxError> {
        let within = Self::SIDES.contains(&side);
        within.then_some(Self(side)).ok_or(WorkBoxError(side))
    }

    /// The length of the box's sides, in model units.
    pub fn side(self) -> f32 {
        self.0
    }

    /// The cube itself, around the origin.
    pub fn bounds(self) -> Aabb {
        let half = Vec3::splat(self.0 / 2.0);
        Aabb::new(-half, half)
    }

    /// The distance that a blank field in this box has everywhere, in model units.
    pub fn blank_distance(self) -> f32 {
        BLANK_DISTANCE * self.0
    }
}

impl Default for WorkBox {
    /// A box with sides of two model units.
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
            assert!(WorkBox::new(side).is_err(), "{side}");
        }
    }
}

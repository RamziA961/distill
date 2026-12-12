//! The room a grid leaves around its mesh for the steps that grow it.
//!
//! Steps say how far they reach, and the grid leaves that much room on every side. Where a
//! result still comes within [`GROW_WITHIN_VOXELS`] of a face of the grid, as a step that
//! turns or moves the model can without saying so, that side gets more room. Room comes in
//! steps of [`ROOM_STEP`], and shrinks to what is needed only once it is two steps more,
//! so a value dragged back and forth rarely voxelizes the mesh again.

use bevy::prelude::*;
use distill_core::{Aabb, SdfGrid};
use distill_gpu::{FaceMinimums, FaceProbe};

/// Room grows and shrinks in steps of this fraction of the mesh's longest side.
const ROOM_STEP: f32 = 1.0 / 16.0;
/// A side of the grid gets more room when the result comes within this many voxels of it.
const GROW_WITHIN_VOXELS: f32 = 2.0;
/// Rounding error a reach may carry and still fill a whole number of steps.
const STEP_SLACK: f32 = 1e-4;
/// Room added to a side the result reached, as a fraction of the mesh's longest side.
const GROWTH: f32 = 0.25;
/// The most room on any side, as a multiple of the mesh's longest side, so a step that
/// fills the whole grid, whatever its size, does not grow it for ever.
const MAX_ROOM: f32 = 2.0;

/// A distance on each side of a box: `low` below its minimum on each axis, `high` above
/// its maximum.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sides {
    pub low: Vec3,
    pub high: Vec3,
}

impl Sides {
    pub const ZERO: Self = Self::splat(0.0);

    pub const fn splat(value: f32) -> Self {
        Self {
            low: Vec3::splat(value),
            high: Vec3::splat(value),
        }
    }

    /// `bounds` with this much added on each side.
    pub fn around(&self, bounds: &Aabb) -> Aabb {
        Aabb::new(bounds.min - self.low, bounds.max + self.high)
    }

    /// The distance on face `face`, in the order -x, +x, -y, +y, -z, +z of
    /// [`FaceMinimums`].
    pub fn face(&self, face: usize) -> f32 {
        let side = if face.is_multiple_of(2) {
            self.low
        } else {
            self.high
        };
        side[face / 2]
    }

    fn face_mut(&mut self, face: usize) -> &mut f32 {
        let side = if face.is_multiple_of(2) {
            &mut self.low
        } else {
            &mut self.high
        };
        &mut side[face / 2]
    }

    fn map(self, f: impl Fn(f32) -> f32) -> Self {
        Self {
            low: self.low.map(&f),
            high: self.high.map(&f),
        }
    }

    fn zip(self, other: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        let zip = |a: Vec3, b: Vec3| Vec3::new(f(a.x, b.x), f(a.y, b.y), f(a.z, b.z));
        Self {
            low: zip(self.low, other.low),
            high: zip(self.high, other.high),
        }
    }
}

/// The room an entity's grid leaves around its mesh, from how far its pipeline's steps say
/// they reach and how far their result did. An entity without one is voxelized with no room.
#[derive(Component, Debug, Default)]
pub struct GridRoom {
    /// The room the grid is fitted to: `None` until the steps' reach is known, and the mesh
    /// is not voxelized till then.
    applied: Option<Sides>,
    /// How far the steps say they reach, together.
    stated: f32,
    /// Room added on sides the result reached that the steps did not say they would.
    grown: Sides,
    /// Faces the result reaches with all the room a side may have, in [`Sides::face`]
    /// order: the result is cut off there.
    cut: [bool; 6],
    /// A check of the last result's faces, on its way back from the GPU, with its grid.
    probe: Option<(FaceProbe, SdfGrid)>,
}

impl GridRoom {
    /// The room the grid is fitted to, or `None` until it is known.
    pub fn applied(&self) -> Option<Sides> {
        self.applied
    }

    /// How far the steps say they reach, together.
    pub fn stated(&self) -> f32 {
        self.stated
    }

    /// Room added on sides the result reached that the steps did not say they would.
    pub fn grown(&self) -> Sides {
        self.grown
    }

    /// Faces the result reaches with all the room a side may have, in the order -x, +x,
    /// -y, +y, -z, +z: the result is cut off there.
    pub fn cut(&self) -> [bool; 6] {
        self.cut
    }

    /// Whether the room is what the result needs: no check of the faces is on its way.
    pub fn is_settled(&self) -> bool {
        self.probe.is_none()
    }

    /// Sets how far the steps reach, together, for a mesh whose longest side is `longest`,
    /// and works out the room. Returns whether the room changed.
    pub(crate) fn set_stated(&mut self, stated: f32, longest: f32) -> bool {
        self.stated = stated;
        let step = ROOM_STEP * longest;
        let most = MAX_ROOM * longest;
        let wanted = self
            .grown
            .map(|grown| ((stated + grown) / step - STEP_SLACK).ceil() * step)
            // Adding 0 turns the -0 that rounding a reach of zero up gives into 0.
            .map(|room| room.clamp(0.0, most) + 0.0);
        let Some(applied) = self.applied else {
            self.applied = Some(wanted);
            return true;
        };
        // Grow at once; shrink once two steps more than wanted are left.
        let room = applied.zip(wanted, |applied, wanted| {
            if wanted > applied || applied - wanted > 1.5 * step {
                wanted
            } else {
                applied
            }
        });
        let changed = room != applied;
        self.applied = Some(room);
        changed
    }

    /// Keeps `probe`, checking the faces of a result on `grid`, until it is back.
    pub(crate) fn probe(&mut self, probe: FaceProbe, grid: SdfGrid) {
        self.probe = Some((probe, grid));
    }

    /// The check of the faces on its way, if one is, with the grid it checks.
    pub(crate) fn pending_probe(&self) -> Option<&(FaceProbe, SdfGrid)> {
        self.probe.as_ref()
    }

    /// Gives sides the result came close to more room, and takes back grown room from
    /// sides it stays well clear of, from `minimums`, the lowest value on each face of
    /// `grid`, which the check on its way read; the mesh's longest side is `longest`.
    ///
    /// Room is taken back so that a result that once reached a side, such as a script
    /// caught halfway through an edit, does not leave the grid large, and its voxels
    /// coarse, for good. A face's lowest value is at most its distance to the surface for a
    /// true distance, so only half the clearance it shows is taken back, in whole steps of
    /// [`ROOM_STEP`], leaving room for fields up to twice as steep as a distance. It comes
    /// back over a few runs, to within an eighth of the longest side.
    pub(crate) fn probed(&mut self, minimums: FaceMinimums, grid: &SdfGrid, longest: f32) {
        self.probe = None;
        let Some(applied) = self.applied else {
            return;
        };
        let most = MAX_ROOM * longest;
        let (growth, step) = (GROWTH * longest, ROOM_STEP * longest);
        for (face, minimum) in minimums.into_iter().enumerate() {
            let clearance = minimum - GROW_WITHIN_VOXELS * grid.voxel_size;
            let near = clearance < 0.0;
            let full = applied.face(face) >= most;
            self.cut[face] = near && full;
            let grown = self.grown.face_mut(face);
            if near && !full {
                *grown = (*grown + growth).min(most);
            } else if !near {
                let spare = (0.5 * clearance / step).floor() * step;
                *grown = (*grown - spare).max(0.0);
            }
        }
    }

    /// Forgets the check on its way, as one that cannot be read.
    pub(crate) fn drop_probe(&mut self) {
        self.probe = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faces(sides: Sides) -> [f32; 6] {
        std::array::from_fn(|face| sides.face(face))
    }

    #[test]
    fn room_is_whole_steps_of_what_the_steps_reach() {
        let mut room = GridRoom::default();
        assert!(room.applied().is_none());
        assert!(room.set_stated(0.1, 16.0));
        // Steps of a sixteenth of the longest side: 1.0 here.
        assert_eq!(room.applied(), Some(Sides::splat(1.0)));
        // Still inside that step: nothing to voxelize again.
        assert!(!room.set_stated(0.9, 16.0));
        assert!(!room.set_stated(1.0, 16.0));
        assert!(room.set_stated(1.5, 16.0));
        assert_eq!(room.applied(), Some(Sides::splat(2.0)));
    }

    #[test]
    fn room_shrinks_to_what_is_needed_once_it_is_two_steps_more() {
        let mut room = GridRoom::default();
        room.set_stated(3.0, 16.0);
        // A step more than needed, which a value dragged back would want again.
        assert!(!room.set_stated(1.5, 16.0));
        assert_eq!(room.applied(), Some(Sides::splat(3.0)));
        // Two steps more: down to what is needed.
        assert!(room.set_stated(0.5, 16.0));
        assert_eq!(room.applied(), Some(Sides::splat(1.0)));
        assert!(!room.set_stated(0.0, 16.0));
        // Back up a step grows at once.
        assert!(room.set_stated(1.5, 16.0));
        assert_eq!(room.applied(), Some(Sides::splat(2.0)));
        assert!(room.set_stated(0.0, 16.0));
        assert_eq!(room.applied(), Some(Sides::ZERO));
    }

    #[test]
    fn no_room_is_a_plain_zero() {
        let mut room = GridRoom::default();
        room.set_stated(0.0, 16.0);
        assert!(room.applied().unwrap().low.x.is_sign_positive());
    }

    fn grid(voxel_size: f32) -> SdfGrid {
        SdfGrid {
            min: Vec3::ZERO,
            voxel_size,
            resolution: UVec3::splat(8),
        }
    }

    #[test]
    fn sides_the_result_comes_close_to_get_more_room() {
        let mut room = GridRoom::default();
        room.set_stated(0.0, 16.0);
        // Inside on -x, a voxel from +y, clear elsewhere.
        room.probed([-2.0, 5.0, 3.0, 0.5, 9.0, 1.5], &grid(0.5), 16.0);
        assert_eq!(faces(room.grown()), [4.0, 0.0, 0.0, 4.0, 0.0, 0.0]);
        assert!(room.set_stated(0.0, 16.0));
        assert_eq!(
            faces(room.applied().unwrap()),
            [4.0, 0.0, 0.0, 4.0, 0.0, 0.0]
        );
        assert_eq!(room.cut(), [false; 6]);
        // Room the steps say they need comes on top.
        room.set_stated(1.0, 16.0);
        assert_eq!(
            faces(room.applied().unwrap()),
            [5.0, 1.0, 1.0, 5.0, 1.0, 1.0]
        );
    }

    #[test]
    fn grown_room_the_result_stays_well_clear_of_is_taken_back() {
        let mut room = GridRoom::default();
        room.set_stated(0.0, 16.0);
        for _ in 0..3 {
            room.probed([-1.0; 6], &grid(0.5), 16.0);
        }
        assert_eq!(room.grown(), Sides::splat(12.0));
        // Clear of each face by its value less a voxel: half of that comes back, in whole
        // steps of 1. Inside: grown more.
        room.probed(
            [30.0, 2.0, 11.0, -1.0, 100.0, f32::INFINITY],
            &grid(0.5),
            16.0,
        );
        assert_eq!(faces(room.grown()), [0.0, 12.0, 7.0, 16.0, 0.0, 0.0]);
    }

    #[test]
    fn a_side_stops_growing_at_its_most_and_reports_the_cut() {
        let mut room = GridRoom::default();
        room.set_stated(0.0, 16.0);
        for _ in 0..20 {
            room.probed([-1.0, 5.0, 5.0, 5.0, 5.0, 5.0], &grid(0.5), 16.0);
            room.set_stated(0.0, 16.0);
        }
        assert_eq!(room.applied().unwrap().face(0), 32.0);
        assert_eq!(room.cut(), [true, false, false, false, false, false]);
    }
}

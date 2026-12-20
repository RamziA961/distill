//! The room a grid leaves around its mesh for the steps that grow it.
//!
//! Before the grid is fitted, and whenever the steps change, a rough look finds where
//! their result reaches: the mesh voxelized at the corners of cells a 32nd of its longest
//! side apart, over the largest box the grid may take, the steps run there at corners, and
//! the box of the corners inside the solid and of where its surface crosses the edges
//! between them read back. Each side gets room for that box, and a side the solid reaches the box's face on is unbounded, such as under a
//! ground plane: it gets none and is reported as cut. So a step that grows or moves the
//! model needs to say nothing for the grid to fit it, and the mesh is voxelized once. The
//! steps' stated reach is the least room a side gets.
//!
//! The rough look sees only corners, so detail finer than a cell can lie past what it
//! finds, and a step that samples its input's detail sees it smoothed. After each run on
//! the fitted grid, room follows the result's solid as found there: the voxels inside it, which are what the result
//! is however steep its field and wherever its values away from the surface come from.
//! Each side gets as much room as keeps the solid [`CLEAR_VOXELS`] from its face, set
//! straight to that, up or down, once a check of the faces says where the solid is. Where
//! the solid reaches a face, how far it goes on past it is unknown, so that side's room
//! doubles until it does not, as for a step that turns or moves the model without saying
//! how far. A side the solid still reaches with all the room a side may have, such as
//! under a ground plane, is unbounded: its grown room is taken back and it is reported as
//! cut. Room comes in steps of [`ROOM_STEP`], and shrinks only once it is two steps more
//! than needed, so a value dragged back and forth rarely voxelizes the mesh again. The
//! grid's margin beyond the room holds a small reach by itself, so reach that fits in it
//! takes no room.
//!
//! A part wholly outside the grid leaves no voxel inside it, so room cannot follow it.
//! Where the field heads below zero within a voxel past a face, as it does towards such a
//! part, the face is reported ([`GridRoom::heads_past`]) rather than grown: values outside
//! the solid can come from the grid itself, and room grown from them can grow and shrink
//! for ever. A step that moves a part out of the grid says how far it reaches.

use bevy::prelude::*;
use distill_core::{Aabb, BRICK, SdfGrid};
use distill_gpu::{CornerExtent, FaceProbe, FaceReport};

use super::gpu_voxelize::EDGE_MARGIN;

/// Room grows and shrinks in steps of this fraction of the mesh's longest side.
const ROOM_STEP: f32 = 1.0 / 16.0;
/// How many voxels each side's room keeps the solid from the grid's face, so that the
/// surface around it, and the values just outside it, are in the grid.
const CLEAR_VOXELS: f32 = 2.0;
/// Rounding error a reach may carry and still fill a whole number of steps.
const STEP_SLACK: f32 = 1e-4;
/// The least room grown on a side the result reached, as a fraction of the mesh's longest
/// side. A side reached again has its grown room doubled.
const GROWTH: f32 = 0.25;
/// The most room on any side, as a multiple of the mesh's longest side, so a step that
/// fills the whole grid, whatever its size, does not grow it for ever.
const MAX_ROOM: f32 = 2.0;
/// How far apart the corners of a rough look are, as a fraction of the mesh's longest
/// side: half of [`ROOM_STEP`], so it costs little (on the example cow, about 12 ms of
/// GPU time), and what it misses of a curve's bulge is a small part of a step.
const ROUGH_SPACING: f32 = 1.0 / 32.0;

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
    /// [`FaceReport::lowest`].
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
    /// Faces the result reached with all the room their side may have grown, in
    /// [`Sides::face`] order, each with its lowest value as last checked. They do not grow
    /// again till the result leaves them, or new steps change that value.
    unbounded: [Option<f32>; 6],
    /// The room grown on each side before the result reached its face, in [`Sides::face`]
    /// order, while it still does: given back if the side turns out unbounded.
    before_growing: [Option<f32>; 6],
    /// Faces the field heads below zero within a voxel past, without reaching them, in
    /// [`Sides::face`] order, as last checked: a part may lie outside the grid there.
    heads_past: [bool; 6],
    /// What the steps compute, as [`Self::set_steps`] was last given it.
    steps: Option<u64>,
    /// Whether the steps have changed since the last check of the faces.
    steps_changed: bool,
    /// A check of the last result's faces, on its way back from the GPU, with its grid.
    probe: Option<(FaceProbe, SdfGrid)>,
    /// Whether a rough look at what the steps compute is on its way: the room waits for it.
    looking: bool,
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

    /// Faces the field heads below zero within a voxel past, without reaching them, in the
    /// order -x, +x, -y, +y, -z, +z, as last checked: a part may lie outside the grid
    /// there, lost to the result, which more room would not find unless a step says how
    /// far it reaches.
    pub fn heads_past(&self) -> [bool; 6] {
        self.heads_past
    }

    /// Whether the room is what the result needs: no rough look and no check of the faces
    /// is on its way.
    pub fn is_settled(&self) -> bool {
        self.probe.is_none() && !self.looking
    }

    /// Whether a rough look at what the steps compute is on its way.
    pub(crate) fn is_looking(&self) -> bool {
        self.looking
    }

    /// Sets how far the steps reach, together, for a mesh whose longest side is `longest`,
    /// and works out the room, less `free`, the reach the grid's margin holds without any
    /// (see [`free_reach`]). Returns whether the room changed.
    /// While a rough look is on its way, the room waits for it and does not change.
    pub(crate) fn set_stated(&mut self, stated: f32, longest: f32, free: f32) -> bool {
        self.stated = stated;
        if self.looking {
            return false;
        }
        let step = ROOM_STEP * longest;
        let most = MAX_ROOM * longest;
        let wanted = self
            .grown
            .map(|grown| ((stated + grown - free).max(0.0) / step - STEP_SLACK).ceil() * step)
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

    /// Sets what the steps compute, as a number that changes with it, and returns whether
    /// it is new: the first given, or another than the last. When it changes, a check on
    /// its way is of a result that is gone, and a face found unbounded is checked again by
    /// the next result.
    pub(crate) fn set_steps(&mut self, steps: u64) -> bool {
        let last = self.steps.replace(steps);
        if last.is_some_and(|last| last != steps) {
            self.steps_changed = true;
            self.probe = None;
        }
        last != Some(steps)
    }

    /// What the steps compute, as [`Self::set_steps`] was last given it.
    pub(crate) fn steps(&self) -> Option<u64> {
        self.steps
    }

    /// Waits for a rough look at what the steps compute before the room changes again. A
    /// check of the faces on its way, of a run of the same steps, is read once it is in.
    pub(crate) fn look(&mut self) {
        self.looking = true;
    }

    /// Gives up the rough look on its way, as one that cannot be made: room follows the
    /// stated reach and the checks of the faces alone.
    pub(crate) fn look_failed(&mut self) {
        self.looking = false;
    }

    /// Sets the room for steps whose result is the mesh itself, as when none run: none
    /// beyond the stated reach, and no side cut.
    pub(crate) fn mesh_alone(&mut self) {
        self.looking = false;
        self.steps_changed = false;
        self.grown = Sides::ZERO;
        self.cut = [false; 6];
        self.unbounded = [None; 6];
        self.before_growing = [None; 6];
    }

    /// Sets each side's grown room from `extent`, a rough look at the result over the grid
    /// [`rough_grid`] gave for the mesh's bounds `mesh`, and the room from it, less `free`
    /// as for [`Self::set_stated`]: at once, so a check of the faces of a run on the grid
    /// it replaces is seen to be of another room, and dropped.
    ///
    /// A side whose face the solid does not reach gets as much room as the solid reaches
    /// past the mesh, beyond what the steps say they reach, as the look places it: flat
    /// faces where they are, and curved ones short of their bulge by about a cell's square
    /// over four times their radius, which the room's rounding up to a step mostly holds.
    /// Where it does not, the check of the faces after the run grows the room. A side whose
    /// face the solid reaches, with all the room a side may have, is unbounded: it gets
    /// none and is cut. The checks of the faces after each run then go on from there, as
    /// for the same steps.
    pub(crate) fn rough(&mut self, extent: &CornerExtent, mesh: &Aabb, free: f32) {
        self.looking = false;
        self.steps_changed = false;
        let longest = (mesh.max - mesh.min).max_element();
        let most = MAX_ROOM * longest;
        for face in 0..6 {
            self.before_growing[face] = None;
            self.cut[face] = extent.touches(face);
            self.unbounded[face] = self.cut[face].then_some(extent.lowest[face]);
            let past = match extent.solid {
                Some(solid) if !self.cut[face] => beyond(face, &solid, mesh),
                _ => 0.0,
            };
            *self.grown.face_mut(face) = (past - self.stated).clamp(0.0, most);
        }
        self.set_stated(self.stated, longest, free);
    }

    /// Keeps `probe`, checking the faces of a result on `grid`, until it is back.
    pub(crate) fn probe(&mut self, probe: FaceProbe, grid: SdfGrid) {
        self.probe = Some((probe, grid));
    }

    /// The check of the faces on its way, if one is, with the grid it checks.
    pub(crate) fn pending_probe(&self) -> Option<&(FaceProbe, SdfGrid)> {
        self.probe.as_ref()
    }

    /// Sets each side's grown room from where the solid is, from `report`, which the
    /// check on its way found of a result on `grid`; the mesh's bounds are `mesh`.
    ///
    /// A side whose face the solid does not reach gets as much room as the solid reaches
    /// past the mesh, beyond what the steps say they reach, which with the grid's margin
    /// keeps it more than [`CLEAR_VOXELS`] from the face: more if the solid
    /// comes closer, less if it has gone, such as after a script caught halfway through an
    /// edit, so the grid is not left large, and its voxels coarse, for good. The solid is
    /// what the result is, whatever the grid, so room set to hold it is still right on the
    /// grid it makes: values away from the surface would not be, as a step that reads past
    /// the grid's edge or scales its field down has them depend on the grid, and room set
    /// from them could grow and shrink in turn for ever.
    ///
    /// A side whose face the solid reaches has its grown room doubled, as how far the
    /// solid goes past it is unknown, so a result far past it takes few rounds to fit, up
    /// to [`MAX_ROOM`]. A side the solid still reaches with that much room is unbounded:
    /// more room does not help, as for a ground plane, so the room grown since the solid
    /// first reached it is given back, and the face is reported as cut until the solid
    /// leaves it. New steps whose result reaches it differently, its lowest value moving by
    /// more than a voxel, may grow it again; others, such as a value dragged elsewhere on
    /// the model, leave it be.
    pub(crate) fn probed(&mut self, report: FaceReport, grid: &SdfGrid, mesh: &Aabb) {
        self.probe = None;
        let Some(applied) = self.applied else {
            return;
        };
        let longest = (mesh.max - mesh.min).max_element();
        let most = MAX_ROOM * longest;
        let solid = report.solid_bounds(grid);
        self.heads_past = std::array::from_fn(|face| report.heads_past(face));
        for (face, lowest) in report.lowest.into_iter().enumerate() {
            let grown = self.grown.face_mut(face);
            if !report.touches(face) {
                self.unbounded[face] = None;
                self.before_growing[face] = None;
                self.cut[face] = false;
                // How far the solid reaches past the mesh's bounds on this side, to the
                // centres of its outermost voxels, of which the steps' stated reach holds
                // the first part. The grid's margin keeps the surface beyond those
                // centres, within a voxel of them, clear of the face (see `free_reach`).
                let past = solid.map_or(f32::NEG_INFINITY, |solid| {
                    beyond(face, &solid, mesh) - 0.5 * grid.voxel_size
                });
                *grown = (past - self.stated).clamp(0.0, most);
                continue;
            }
            if let Some(last) = self.unbounded[face] {
                if self.steps_changed && (lowest - last).abs() > grid.voxel_size {
                    self.unbounded[face] = None;
                } else {
                    self.unbounded[face] = Some(lowest);
                    self.cut[face] = true;
                    continue;
                }
            }
            let full = applied.face(face) >= most;
            if full {
                if let Some(before) = self.before_growing[face].take() {
                    self.unbounded[face] = Some(lowest);
                    *grown = before;
                }
                self.cut[face] = true;
            } else {
                self.cut[face] = false;
                self.before_growing[face].get_or_insert(*grown);
                *grown = (2.0 * *grown).max(GROWTH * longest).min(most);
            }
        }
        self.steps_changed = false;
    }

    /// Forgets the check on its way, as one that cannot be read.
    pub(crate) fn drop_probe(&mut self) {
        self.probe = None;
    }
}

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

/// How far a result may reach past `mesh`, the mesh's bounds, on a grid of about
/// `resolution`³ voxels with no room, and stay more than [`CLEAR_VOXELS`] from the grid's
/// faces: the margin [`SdfGrid::fit`] leaves, less that many voxels and one more. Reach up to that needs no room.
pub(crate) fn free_reach(mesh: &Aabb, resolution: u32) -> f32 {
    let (Some(margin), Ok(grid)) = (
        SdfGrid::margin_width(mesh, resolution, EDGE_MARGIN),
        SdfGrid::fit(mesh, resolution, EDGE_MARGIN),
    ) else {
        return 0.0;
    };
    (margin - (CLEAR_VOXELS + 1.0) * grid.voxel_size).max(0.0)
}

/// How far `solid` reaches past `mesh` on face `face`, in [`Sides::face`] order: negative
/// if it stops short of it.
fn beyond(face: usize, solid: &Aabb, mesh: &Aabb) -> f32 {
    let axis = face / 2;
    if face.is_multiple_of(2) {
        mesh.min[axis] - solid.min[axis]
    } else {
        solid.max[axis] - mesh.max[axis]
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
        assert!(room.set_stated(0.1, 16.0, 0.0));
        // Steps of a sixteenth of the longest side: 1.0 here.
        assert_eq!(room.applied(), Some(Sides::splat(1.0)));
        // Still inside that step: nothing to voxelize again.
        assert!(!room.set_stated(0.9, 16.0, 0.0));
        assert!(!room.set_stated(1.0, 16.0, 0.0));
        assert!(room.set_stated(1.5, 16.0, 0.0));
        assert_eq!(room.applied(), Some(Sides::splat(2.0)));
    }

    #[test]
    fn room_shrinks_to_what_is_needed_once_it_is_two_steps_more() {
        let mut room = GridRoom::default();
        room.set_stated(3.0, 16.0, 0.0);
        // A step more than needed, which a value dragged back would want again.
        assert!(!room.set_stated(1.5, 16.0, 0.0));
        assert_eq!(room.applied(), Some(Sides::splat(3.0)));
        // Two steps more: down to what is needed.
        assert!(room.set_stated(0.5, 16.0, 0.0));
        assert_eq!(room.applied(), Some(Sides::splat(1.0)));
        assert!(!room.set_stated(0.0, 16.0, 0.0));
        // Back up a step grows at once.
        assert!(room.set_stated(1.5, 16.0, 0.0));
        assert_eq!(room.applied(), Some(Sides::splat(2.0)));
        assert!(room.set_stated(0.0, 16.0, 0.0));
        assert_eq!(room.applied(), Some(Sides::ZERO));
    }

    #[test]
    fn reach_the_grids_margin_holds_takes_no_room() {
        let mut room = GridRoom::default();
        assert!(room.set_stated(0.3, 16.0, 0.5));
        assert_eq!(room.applied(), Some(Sides::ZERO));
        // Past it, only what is left over is rounded up to a whole step.
        assert!(room.set_stated(1.4, 16.0, 0.5));
        assert_eq!(room.applied(), Some(Sides::splat(1.0)));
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

    #[test]
    fn no_room_is_a_plain_zero() {
        let mut room = GridRoom::default();
        room.set_stated(0.0, 16.0, 0.0);
        assert!(room.applied().unwrap().low.x.is_sign_positive());
    }

    /// The mesh the tests' rooms are around: 16 on a side.
    const MESH: Aabb = Aabb {
        min: Vec3::ZERO,
        max: Vec3::splat(16.0),
    };

    /// A grid of half-unit voxels around [`MESH`], with plenty of room.
    const GRID: SdfGrid = SdfGrid {
        min: Vec3::splat(-40.0),
        voxel_size: 0.5,
        resolution: UVec3::splat(192),
    };

    /// What a check finds of a result whose lowest value on each face is `lowest` and whose
    /// voxels inside fill `solid`, in model units, on [`GRID`].
    fn report(lowest: [f32; 6], solid: Option<Aabb>) -> FaceReport {
        let index = |p: Vec3| ((p - GRID.min) / GRID.voxel_size).round().as_uvec3();
        FaceReport {
            lowest,
            // Rising past each face, as a distance from a solid inside does.
            past: lowest.map(|value| value + GRID.voxel_size),
            solid: solid.map(|solid| (index(solid.min), index(solid.max))),
        }
    }

    #[test]
    fn a_side_the_solid_reaches_doubles_and_the_others_hold_the_solid() {
        let mut room = GridRoom::default();
        room.set_stated(0.0, 16.0, 0.0);
        // The solid reaches -x, and goes 1.5 past the mesh on +y without reaching it: to
        // 1.25 past it, the centre of its last voxel.
        let solid = Aabb::new(Vec3::new(-40.0, 0.0, 0.0), Vec3::new(16.0, 17.5, 16.0));
        room.probed(
            report([-2.0, 5.0, 3.0, 0.5, 9.0, 1.5], Some(solid)),
            &GRID,
            &MESH,
        );
        assert_eq!(faces(room.grown()), [4.0, 0.0, 0.0, 1.25, 0.0, 0.0]);
        assert!(room.set_stated(0.0, 16.0, 0.0));
        assert_eq!(
            faces(room.applied().unwrap()),
            [4.0, 0.0, 0.0, 2.0, 0.0, 0.0]
        );
        assert_eq!(room.cut(), [false; 6]);
        // Reached again, doubled.
        room.probed(
            report([-2.0, 5.0, 3.0, 5.0, 9.0, 1.5], Some(solid)),
            &GRID,
            &MESH,
        );
        assert_eq!(room.grown().face(0), 8.0);
        // Room the steps say they need comes on top, and holds the first part of what the
        // solid needs.
        room.set_stated(1.0, 16.0, 0.0);
        room.probed(
            report([2.0, 5.0, 3.0, 5.0, 9.0, 1.5], Some(solid)),
            &GRID,
            &MESH,
        );
        assert_eq!(faces(room.grown()), [32.0, 0.0, 0.0, 0.25, 0.0, 0.0]);
    }

    /// Room set from the solid is the same however the result's values away from it
    /// change with the grid, as they do for a step that scales its field down or reads
    /// past the grid's edge: it does not grow and shrink in turn.
    #[test]
    fn room_follows_the_solid_not_the_values_around_it() {
        let mut room = GridRoom::default();
        room.set_stated(0.0, 16.0, 0.0);
        // 2.75 past the mesh on -x, to the centre of its last voxel.
        let solid = Aabb::new(Vec3::new(-3.0, 0.0, 0.0), Vec3::new(16.0, 16.0, 16.0));
        // Faces just over zero, as a field scaled down far from its surface has them, then
        // well clear: the solid decides.
        for lowest in [0.01, 6.0, 0.01, 6.0] {
            room.probed(report([lowest; 6], Some(solid)), &GRID, &MESH);
            assert_eq!(faces(room.grown()), [2.75, 0.0, 0.0, 0.0, 0.0, 0.0]);
        }
        // Gone, as after a script caught halfway through an edit: taken back.
        room.probed(report([6.0; 6], Some(MESH)), &GRID, &MESH);
        assert_eq!(room.grown(), Sides::ZERO);
        // Nothing solid at all needs no room.
        room.probed(report([6.0; 6], None), &GRID, &MESH);
        assert_eq!(room.grown(), Sides::ZERO);
    }

    #[test]
    fn a_side_the_result_reaches_with_all_its_room_is_given_back_and_cut() {
        let mut room = GridRoom::default();
        room.set_stated(0.0, 16.0, 0.0);
        // A ground plane under the mesh: inside all along -y, and across the sides below it.
        let plane = report([-1.0, -1.0, -1.0, 5.0, -1.0, -1.0], Some(MESH));
        // The room on the sides it reaches doubles, up to twice the mesh's longest side.
        for grown in [4.0, 8.0, 16.0, 32.0] {
            room.probed(plane, &GRID, &MESH);
            room.set_stated(0.0, 16.0, 0.0);
            assert_eq!(
                faces(room.grown()),
                [grown, grown, grown, 0.0, grown, grown]
            );
            assert_eq!(room.cut(), [false; 6]);
        }
        // Reached with all of it: given back, and cut while the plane is there.
        let cut = [true, true, true, false, true, true];
        for _ in 0..2 {
            room.probed(plane, &GRID, &MESH);
            room.set_stated(0.0, 16.0, 0.0);
            assert_eq!(room.grown(), Sides::ZERO);
            assert_eq!(room.applied(), Some(Sides::ZERO));
            assert_eq!(room.cut(), cut);
        }
        // Once the result leaves a face, it may grow again.
        room.probed(report([5.0; 6], Some(MESH)), &GRID, &MESH);
        assert_eq!(room.cut(), [false; 6]);
        room.probed(plane, &GRID, &MESH);
        assert_eq!(faces(room.grown()), [4.0, 4.0, 4.0, 0.0, 4.0, 4.0]);
    }

    #[test]
    fn new_steps_may_grow_a_side_found_unbounded() {
        let mut room = GridRoom::default();
        room.set_steps(1);
        room.set_stated(0.0, 16.0, 0.0);
        let plane = report([-1.0, 5.0, 5.0, 5.0, 5.0, 5.0], Some(MESH));
        for _ in 0..5 {
            room.probed(plane, &GRID, &MESH);
            room.set_stated(0.0, 16.0, 0.0);
        }
        assert!(room.cut()[0]);
        assert_eq!(room.grown(), Sides::ZERO);
        // The same steps again change nothing, nor do others that leave the face as it
        // was, such as a value dragged elsewhere on the model.
        room.set_steps(1);
        room.probed(plane, &GRID, &MESH);
        room.set_steps(2);
        room.probed(plane, &GRID, &MESH);
        assert_eq!(room.grown(), Sides::ZERO);
        assert!(room.cut()[0]);
        // Steps that reach it differently, such as the model moved towards that side, may
        // grow it again.
        room.set_steps(3);
        let moved = report([-3.0, 5.0, 5.0, 5.0, 5.0, 5.0], Some(MESH));
        room.probed(moved, &GRID, &MESH);
        assert_eq!(room.grown().face(0), 4.0);
        assert!(!room.cut()[0]);
    }

    /// A part just outside the grid, which no voxel is inside, is reported, not grown:
    /// values outside the solid could as well come from the grid itself.
    #[test]
    fn a_side_the_field_heads_past_is_reported_not_grown() {
        let mut room = GridRoom::default();
        room.set_stated(0.0, 16.0, 0.0);
        // Heading below zero half a voxel past +x.
        let mut heading = report([5.0, 0.25, 5.0, 5.0, 5.0, 5.0], Some(MESH));
        heading.past[1] = -0.25;
        room.probed(heading, &GRID, &MESH);
        assert_eq!(room.grown(), Sides::ZERO);
        assert_eq!(room.heads_past(), [false, true, false, false, false, false]);
        assert_eq!(room.cut(), [false; 6]);
        // Gone once the field no longer heads there.
        room.probed(report([5.0; 6], Some(MESH)), &GRID, &MESH);
        assert_eq!(room.heads_past(), [false; 6]);
        // A face the solid reaches is grown, not reported.
        let mut reached = report([5.0, -0.5, 5.0, 5.0, 5.0, 5.0], Some(MESH));
        reached.past[1] = -1.0;
        room.probed(reached, &GRID, &MESH);
        assert_eq!(room.heads_past(), [false; 6]);
        assert_eq!(room.grown().face(1), 4.0);
    }

    #[test]
    fn room_the_steps_state_is_never_given_back() {
        let mut room = GridRoom::default();
        // The steps say they reach as far as a side may have.
        room.set_stated(40.0, 16.0, 0.0);
        assert_eq!(room.applied(), Some(Sides::splat(32.0)));
        room.probed(report([-1.0; 6], Some(MESH)), &GRID, &MESH);
        assert_eq!(room.grown(), Sides::ZERO);
        assert_eq!(room.cut(), [true; 6]);
        assert!(!room.set_stated(40.0, 16.0, 0.0));
    }

    /// What a rough look finds of a result whose lowest corner value on each face is
    /// `lowest` and which fills `solid`.
    fn rough_look(lowest: [f32; 6], solid: Option<Aabb>) -> CornerExtent {
        CornerExtent { lowest, solid }
    }

    #[test]
    fn the_room_waits_for_a_rough_look_and_follows_it() {
        let mut room = GridRoom::default();
        assert!(room.set_steps(1));
        room.look();
        assert!(!room.set_stated(0.0, 16.0, 0.0));
        assert_eq!(room.applied(), None, "the mesh waits for the look");
        assert!(!room.is_settled());
        // The solid goes 1.5 past the mesh on +y, and runs out of the box on -x.
        let solid = Aabb::new(Vec3::new(-40.0, 0.0, 0.0), Vec3::new(16.0, 17.5, 16.0));
        room.rough(
            &rough_look([-2.0, 5.0, 3.0, 0.5, 9.0, 1.5], Some(solid)),
            &MESH,
            0.0,
        );
        assert!(room.is_settled());
        assert_eq!(faces(room.grown()), [0.0, 0.0, 0.0, 1.5, 0.0, 0.0]);
        assert_eq!(room.cut(), [true, false, false, false, false, false]);
        // Applied as the look lands: nothing left for the stated reach to change.
        assert!(!room.set_stated(0.0, 16.0, 0.0));
        assert_eq!(
            faces(room.applied().unwrap()),
            [0.0, 0.0, 0.0, 2.0, 0.0, 0.0]
        );
        // The steps' stated reach, set before the look is in, is the least a side gets.
        let above = Aabb::new(Vec3::ZERO, Vec3::new(16.0, 17.5, 16.0));
        let mut room = GridRoom::default();
        room.set_steps(1);
        room.look();
        room.set_stated(1.0, 16.0, 0.0);
        room.rough(&rough_look([5.0; 6], Some(above)), &MESH, 0.0);
        assert_eq!(faces(room.grown()), [0.0, 0.0, 0.0, 0.5, 0.0, 0.0]);
        room.set_stated(1.0, 16.0, 0.0);
        assert_eq!(
            faces(room.applied().unwrap()),
            [1.0, 1.0, 1.0, 2.0, 1.0, 1.0]
        );
    }

    /// The check of the faces after a run goes on from where the look left the room: a side
    /// the look found unbounded stays cut rather than growing, and one it missed grows.
    #[test]
    fn checks_after_a_rough_look_go_on_from_it() {
        let mut room = GridRoom::default();
        room.set_steps(1);
        room.look();
        let plane = [-1.0, -1.0, -1.0, 5.0, -1.0, -1.0];
        room.rough(&rough_look(plane, Some(MESH)), &MESH, 0.0);
        room.set_stated(0.0, 16.0, 0.0);
        room.probed(
            report([-0.5, -0.5, -0.5, 5.0, -0.5, -0.5], Some(MESH)),
            &GRID,
            &MESH,
        );
        assert_eq!(room.grown(), Sides::ZERO);
        assert_eq!(room.cut(), [true, true, true, false, true, true]);
        // Detail the look missed reaches +y on the run: grown, as without a look.
        room.probed(
            report([-0.5, -0.5, -0.5, -0.5, -0.5, -0.5], Some(MESH)),
            &GRID,
            &MESH,
        );
        assert_eq!(room.grown().face(3), 4.0);
    }

    /// Steps that run none compute the mesh itself: no look, no room beyond what they
    /// state, and nothing cut.
    #[test]
    fn steps_without_a_look_leave_the_mesh_alone() {
        let mut room = GridRoom::default();
        room.set_steps(1);
        room.look();
        room.rough(&rough_look([-1.0; 6], Some(MESH)), &MESH, 0.0);
        assert_eq!(room.cut(), [true; 6]);
        assert!(room.set_steps(2));
        room.mesh_alone();
        assert_eq!(room.cut(), [false; 6]);
        assert_eq!(room.grown(), Sides::ZERO);
        room.set_stated(0.0, 16.0, 0.0);
        assert_eq!(room.applied(), Some(Sides::ZERO));
        // The same steps again are not new.
        assert!(!room.set_steps(2));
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

//! The room that a grid leaves around its mesh, for steps that make the model larger. It comes
//! in steps of [`ROOM_STEP`].
//!
//! # Before a run: the looks
//!
//! Before the grid is fitted, and whenever the steps change, a rough look finds how far their
//! result reaches. The mesh is voxelized only at the corners of cells, over the largest box that
//! the grid may take. These corners are 1/32 of the mesh's longest side apart. The steps run at
//! the same corners. What is read back is the box around the corners inside the solid and the
//! points where the surface crosses an edge between two corners.
//!
//! Each side gets room for that box. If the solid reaches the face on a side, as a ground plane
//! does, it has no end there. That side gets no room and is reported as cut.
//!
//! A part thinner than those cells, such as the tip of a horn, can lie between their corners. A
//! closer look therefore follows, with corners `looks::CLOSER` times closer together, only over
//! the box where the first look found a surface nearby. This way, a step that grows or moves the
//! model does not have to say so, and the mesh is only voxelized once.
//!
//! # After a run: the check of the faces
//!
//! After each run on the fitted grid, a check of the grid's faces finds the voxels inside the
//! result's solid. Unlike the values away from the surface, these do not depend on how steep the
//! field is or where its values come from.
//!
//! - If the solid does not reach a side's face, the side gets just enough room to keep the solid
//!   `fitted::CLEAR_VOXELS` away from it. The room can grow or shrink for this.
//! - If the solid does reach it, there is detail finer than a cell, which the looks did not see.
//!   The side gets the most room that a side can have, but only once for the same steps. If the
//!   solid reaches it again, the side has no end either, so it gives the room back and is cut.
//!
//! Room only shrinks if there are at least two steps more than needed, so that dragging a value
//! back and forth rarely voxelizes the mesh again. The check also does not take away room that a
//! look gave. A little too much costs nothing, but taking it away would voxelize the mesh and
//! run the steps again. The grid has a margin beyond the room, so a result that reaches only
//! slightly past the mesh needs no room at all.
//!
//! # Parts outside the grid
//!
//! If a part lies completely outside the grid, no voxel is inside it, so the check cannot find
//! it. The field then heads below zero within a voxel past a face. This is only reported
//! ([`GridRoom::heads_past`]), and the grid does not grow for it. Values outside the solid can
//! depend on the grid itself, so room that follows them could grow and shrink forever. The rough
//! look finds such a part if it is larger than a cell.

use bevy::prelude::*;
use distill_core::{Aabb, SdfGrid};
use distill_gpu::{CornerExtent, FaceProbe, FaceReport};

use super::Sides;

/// The step in which room grows and shrinks, as a fraction of the mesh's longest side.
const ROOM_STEP: f32 = 1.0 / 16.0;
/// How much rounding error a reach may have and still count as a whole number of steps.
const STEP_SLACK: f32 = 1e-4;
/// The most room on any side, as a multiple of the mesh's longest side. Without a limit, a step
/// that fills the whole grid, whatever its size, would make it grow forever.
pub(super) const MAX_ROOM: f32 = 2.0;
/// How much larger than the mesh the grid of an entity is, on each side.
///
/// Steps can make a model larger, and what lies outside the grid is cut off. This is measured,
/// first with a rough look and then after each run, so scripts never have to say how far they
/// reach. An entity without this gets no extra room.
#[derive(Component, Debug, Default)]
pub struct GridRoom {
    /// The room that the grid is fitted to, or `None` until it is known how far the steps'
    /// result reaches.
    applied: Option<Sides>,
    /// How far the result reaches past the mesh on each side. The room must contain this.
    reached: Sides,
    /// How far the grid must reach past the mesh on each side because some steps need the whole
    /// surface of their input within it, whatever later steps leave of that.
    held: Sides,
    /// The faces past which the result has no end, in the order of [`Sides::face`]. The result
    /// is cut off there. The side does not grow again until the result no longer reaches it or
    /// the steps change.
    cut: [bool; 6],
    /// The room that each side had before it was given the most room that a side can have,
    /// because a check of the faces found that the result reached it. In the order of
    /// [`Sides::face`], and kept until the steps change.
    ///
    /// A side is only enlarged like this once. If the result reaches it again, it goes back to
    /// this room and is cut. So much room can make the voxels coarser. The detail that reached
    /// the face could then vanish on the larger grid and come back on the smaller one, over and
    /// over.
    before_most: [Option<f32>; 6],
    /// The faces that the field does not reach, but where it heads below zero within a voxel
    /// past them, according to the last check. In the order of [`Sides::face`]. A part may lie
    /// outside the grid there.
    heads_past: [bool; 6],
    /// What the steps compute, as last given to [`Self::set_steps`].
    steps: Option<u64>,
    /// A check of the last result's faces that is on its way back from the GPU, with the grid
    /// that it is for.
    probe: Option<(FaceProbe, SdfGrid)>,
    /// Whether it is known how far the steps' result reaches, from a look or because no look was
    /// needed. If not, a part completely outside the grid may be missed.
    seen: bool,
}

impl GridRoom {
    /// The room that the grid is fitted to, or `None` until it is known.
    pub fn applied(&self) -> Option<Sides> {
        self.applied
    }

    /// How far the result reaches past the mesh on each side, as it was last found.
    pub fn reached(&self) -> Sides {
        self.reached
    }

    /// The faces that the result reaches even with the most room that a side can have, in the
    /// order -x, +x, -y, +y, -z, +z. The result is cut off there.
    pub fn cut(&self) -> [bool; 6] {
        self.cut
    }

    /// The faces that the field does not reach, but where it heads below zero within a voxel
    /// past them, in the order -x, +x, -y, +y, -z, +z, according to the last check. A part may
    /// lie outside the grid there and be missing from the result.
    pub fn heads_past(&self) -> [bool; 6] {
        self.heads_past
    }

    /// Whether the room is what the result of the last run needs. It is not while a check of the
    /// faces is on its way.
    pub fn is_settled(&self) -> bool {
        self.probe.is_none()
    }

    /// Works out the room for how far the result reaches, for a mesh whose longest side is
    /// `longest`. `free` is how far a result can reach without any room, because of the grid's
    /// margin (see `fitted::free_reach`). Returns whether the room changed.
    pub(crate) fn fit(&mut self, longest: f32, free: f32) -> bool {
        let step = ROOM_STEP * longest;
        let most = MAX_ROOM * longest;
        let wanted = self
            .reached
            // A mesh with no size has no steps of room, so it gets none.
            .map(|reached| match step > 0.0 {
                true => ((reached - free).max(0.0) / step - STEP_SLACK).ceil() * step,
                false => 0.0,
            })
            // Rounding up a reach of zero can give -0. Adding 0 turns that into 0.
            .map(|room| room.clamp(0.0, most) + 0.0);
        let Some(applied) = self.applied else {
            self.applied = Some(wanted);
            return true;
        };
        // Grow right away, but only shrink if there are at least two steps more than wanted.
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

    /// Sets what the steps compute, as a number that changes when they do. If it changes, any
    /// check that is on its way is for a result that no longer exists.
    pub(crate) fn set_steps(&mut self, steps: u64) {
        if self.steps.replace(steps) != Some(steps) {
            self.probe = None;
        }
    }

    /// What the steps compute, as last given to [`Self::set_steps`].
    pub(crate) fn steps(&self) -> Option<u64> {
        self.steps
    }

    /// Continues without a rough look, because it could not be made. The room then only follows
    /// the checks of the faces, which find again which sides of the new steps are cut.
    pub(crate) fn look_failed(&mut self) {
        self.seen = false;
        self.held = Sides::ZERO;
        self.cut = [false; 6];
        self.before_most = [None; 6];
    }

    /// Sets the room for steps whose result is the mesh itself, for example because none run.
    /// There is no room, and no side is cut.
    pub(crate) fn mesh_alone(&mut self) {
        self.look_failed();
        self.seen = true;
        self.reached = Sides::ZERO;
    }

    /// Sets the room from a rough look at the result, `extent`, and from looks at each input
    /// that must lie completely in the grid, `inputs`. The looks were made on the grid that
    /// `looks::rough_grid` returned for the mesh's bounds, `mesh`. `free` has the same meaning
    /// as for [`Self::fit`]. The room is set right away. If a check of the faces is still on its
    /// way for a run on the old grid, it can then be recognised as being for other room, and is
    /// dropped.
    ///
    /// If the solid does not reach a side's face, the side gets as much room as the solid
    /// reaches past the mesh, according to the look. Flat faces are placed exactly. A curved
    /// surface can bulge past what the look found by about the square of a cell's width divided
    /// by four times its radius. Rounding the room up to a whole step usually covers this. If it
    /// does not, the check of the faces after the run enlarges the room.
    ///
    /// If the solid reaches the face, even though the look's grid has the most room that a side
    /// can have, it has no end there. The side gets no room and is cut. An input with no end on
    /// that side does not ask for room there either. The checks of the faces after each run then
    /// continue from this state.
    pub(crate) fn rough(
        &mut self,
        extent: &CornerExtent,
        inputs: &[CornerExtent],
        mesh: &Aabb,
        free: f32,
    ) {
        self.seen = true;
        let longest = (mesh.max - mesh.min).max_element();
        let most = MAX_ROOM * longest;
        // How far something that a look found reaches past the mesh on a side, if it ends there.
        let past = |extent: &CornerExtent, face: usize| match extent.solid {
            Some(solid) if !extent.touches(face) => Sides::reached(&solid, mesh).face(face),
            _ => 0.0,
        };
        for face in 0..6 {
            let held = inputs.iter().map(|input| past(input, face));
            *self.held.face_mut(face) = held.fold(0.0, f32::max).min(most);
            self.before_most[face] = None;
            self.cut[face] = extent.touches(face);
            *self.reached.face_mut(face) = past(extent, face)
                .clamp(0.0, most)
                .max(self.held.face(face));
        }
        self.fit(longest, free);
    }

    /// Keeps `probe`, a check of the faces of a result on `grid`, until its result is back.
    pub(crate) fn probe(&mut self, probe: FaceProbe, grid: SdfGrid) {
        self.probe = Some((probe, grid));
    }

    /// The check of the faces that is on its way, if there is one, with the grid that it is for.
    pub(crate) fn pending_probe(&self) -> Option<&(FaceProbe, SdfGrid)> {
        self.probe.as_ref()
    }

    /// Sets how far the result reaches on each side, based on `report`, the result of the check
    /// that was on its way. It says where the solid is on `grid`. The mesh's bounds are `mesh`.
    ///
    /// If the solid does not reach a side's face, the side gets as much room as the solid
    /// reaches past the mesh. Together with the grid's margin, this keeps the solid more than
    /// `fitted::CLEAR_VOXELS` away from the face. The room grows if the solid comes closer than
    /// that. It shrinks if the solid is further away, but only if no look has seen the side, or
    /// if the side was given the most room that it can have, because so much room can make the
    /// voxels coarse.
    ///
    /// The solid is the same whatever the grid is, so room that was set to contain it is still
    /// right on the new grid. This would not be true for values away from the surface. They
    /// depend on the grid if a step reads past the grid's edge or scales its field down, so room
    /// that follows them could grow and shrink forever.
    ///
    /// If the solid reaches a side's face but the rough look did not find this, there is detail
    /// finer than the look's cells. How far it goes past the face is not known, so the side gets
    /// the most room that a side can have, [`MAX_ROOM`], but only once for these steps. If the
    /// solid reaches the side again, it has no end there, as when a look finds a ground plane.
    /// The room is given back, and the face stays cut until the solid no longer reaches it or
    /// the steps change.
    pub(crate) fn probed(&mut self, report: FaceReport, grid: &SdfGrid, mesh: &Aabb) {
        self.probe = None;
        let Some(applied) = self.applied else {
            return;
        };
        let most = MAX_ROOM * (mesh.max - mesh.min).max_element();
        let solid = report
            .solid_bounds(grid)
            .map(|solid| Sides::reached(&solid, mesh));
        self.heads_past = std::array::from_fn(|face| report.heads_past(face));
        for face in 0..6 {
            let reached = self.reached.face_mut(face);
            if !report.touches(face) {
                self.cut[face] = false;
                // This is the distance to the centres of the solid's outermost voxels. The
                // surface lies up to a voxel beyond those centres, and the grid's margin keeps
                // it clear of the face (see `free_reach`).
                let past = solid.map_or(f32::NEG_INFINITY, |solid| {
                    solid.face(face) - 0.5 * grid.voxel_size
                });
                let past = past.clamp(0.0, most).max(self.held.face(face));
                // The room from the look is enough, and running again with less gains nothing.
                *reached = if self.seen && self.before_most[face].is_none() {
                    past.max(*reached)
                } else {
                    past
                };
            } else if self.cut[face] {
                // The solid has no end on this side, as was found before.
            } else if let Some(before) = self.before_most[face] {
                *reached = before;
                self.cut[face] = true;
            } else if applied.face(face) >= most {
                self.cut[face] = true;
            } else {
                self.before_most[face] = Some(*reached);
                *reached = most;
            }
        }
    }

    /// Forgets the check that is on its way, because it cannot be read.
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

    /// Fits `room` to a result that reaches `reached` past a mesh that is 16 long on every side,
    /// with the given `free`. Returns whether the room changed.
    fn reach(room: &mut GridRoom, reached: f32, free: f32) -> bool {
        room.reached = Sides::splat(reached);
        room.fit(16.0, free)
    }

    #[test]
    fn room_is_whole_steps_of_how_far_the_result_reaches() {
        let mut room = GridRoom::default();
        assert!(room.applied().is_none());
        assert!(reach(&mut room, 0.1, 0.0));
        // Room comes in steps of a sixteenth of the longest side, which is 1.0 here.
        assert_eq!(room.applied(), Some(Sides::splat(1.0)));
        // This is still within that step, so nothing has to be voxelized again.
        assert!(!reach(&mut room, 0.9, 0.0));
        assert!(!reach(&mut room, 1.0, 0.0));
        assert!(reach(&mut room, 1.5, 0.0));
        assert_eq!(room.applied(), Some(Sides::splat(2.0)));
    }

    #[test]
    fn room_shrinks_to_what_is_needed_once_it_is_two_steps_more() {
        let mut room = GridRoom::default();
        reach(&mut room, 3.0, 0.0);
        // This is one step more than needed. If the value is dragged back, that step would be
        // needed again.
        assert!(!reach(&mut room, 1.5, 0.0));
        assert_eq!(room.applied(), Some(Sides::splat(3.0)));
        // This is two steps more than needed, so the room shrinks to what is needed.
        assert!(reach(&mut room, 0.5, 0.0));
        assert_eq!(room.applied(), Some(Sides::splat(1.0)));
        assert!(!reach(&mut room, 0.0, 0.0));
        // When a step is needed again, the room grows right away.
        assert!(reach(&mut room, 1.5, 0.0));
        assert_eq!(room.applied(), Some(Sides::splat(2.0)));
        assert!(reach(&mut room, 0.0, 0.0));
        assert_eq!(room.applied(), Some(Sides::ZERO));
    }

    #[test]
    fn reach_the_grids_margin_holds_takes_no_room() {
        let mut room = GridRoom::default();
        assert!(reach(&mut room, 0.3, 0.5));
        assert_eq!(room.applied(), Some(Sides::ZERO));
        // Only the part past the free reach is rounded up to a whole step.
        assert!(reach(&mut room, 1.4, 0.5));
        assert_eq!(room.applied(), Some(Sides::splat(1.0)));
    }

    #[test]
    fn no_room_is_a_plain_zero() {
        let mut room = GridRoom::default();
        room.fit(16.0, 0.0);
        assert!(room.applied().unwrap().low.x.is_sign_positive());
    }

    /// The mesh that the tests' rooms are around. It is 16 long on every side.
    const MESH: Aabb = Aabb {
        min: Vec3::ZERO,
        max: Vec3::splat(16.0),
    };

    /// A grid around [`MESH`] with voxels half a unit wide and plenty of room.
    const GRID: SdfGrid = SdfGrid {
        min: Vec3::splat(-40.0),
        voxel_size: 0.5,
        resolution: UVec3::splat(192),
    };

    /// What a check finds on [`GRID`] for a result whose lowest value on each face is `lowest`
    /// and whose inside voxels fill `solid`, in model units.
    fn report(lowest: [f32; 6], solid: Option<Aabb>) -> FaceReport {
        let index = |p: Vec3| ((p - GRID.min) / GRID.voxel_size).round().as_uvec3();
        FaceReport {
            lowest,
            // The values rise past each face, like the distance from a solid inside the grid.
            past: lowest.map(|value| value + GRID.voxel_size),
            solid: solid.map(|solid| (index(solid.min), index(solid.max))),
        }
    }

    /// If the solid reaches a side that no rough look found it to reach, the side gets the most
    /// room that it can have right away. The other sides get enough room to contain the solid.
    #[test]
    fn a_side_the_solid_reaches_gets_the_most_room_and_the_others_hold_the_solid() {
        let mut room = GridRoom::default();
        room.fit(16.0, 0.0);
        // The solid reaches -x. On +y, it goes 1.5 past the mesh without reaching the face. The
        // centre of its last voxel is 1.25 past the mesh.
        let solid = Aabb::new(Vec3::new(-40.0, 0.0, 0.0), Vec3::new(16.0, 17.5, 16.0));
        room.probed(
            report([-2.0, 5.0, 3.0, 0.5, 9.0, 1.5], Some(solid)),
            &GRID,
            &MESH,
        );
        assert_eq!(faces(room.reached()), [32.0, 0.0, 0.0, 1.25, 0.0, 0.0]);
        assert!(room.fit(16.0, 0.0));
        assert_eq!(
            faces(room.applied().unwrap()),
            [32.0, 0.0, 0.0, 2.0, 0.0, 0.0]
        );
        assert_eq!(room.cut(), [false; 6]);
        // With this room, the solid fits.
        room.fit(16.0, 0.0);
        room.probed(
            report([2.0, 5.0, 3.0, 5.0, 9.0, 1.5], Some(solid)),
            &GRID,
            &MESH,
        );
        assert_eq!(faces(room.reached()), [32.0, 0.0, 0.0, 1.25, 0.0, 0.0]);
    }

    /// The room follows the solid, whatever the values away from the solid do. For a step that
    /// scales its field down or reads past the grid's edge, those values change with the grid.
    /// The room must not grow and shrink in turn because of that.
    #[test]
    fn room_follows_the_solid_not_the_values_around_it() {
        let mut room = GridRoom::default();
        room.fit(16.0, 0.0);
        // The solid goes 2.75 past the mesh on -x, up to the centre of its last voxel.
        let solid = Aabb::new(Vec3::new(-3.0, 0.0, 0.0), Vec3::new(16.0, 16.0, 16.0));
        // The values at the faces are first just above zero, as in a field that was scaled down
        // far from its surface, and then well above it. Only the solid must count.
        for lowest in [0.01, 6.0, 0.01, 6.0] {
            room.probed(report([lowest; 6], Some(solid)), &GRID, &MESH);
            assert_eq!(faces(room.reached()), [2.75, 0.0, 0.0, 0.0, 0.0, 0.0]);
        }
        // The part is gone, as when a script was caught halfway through an edit. The room is
        // taken back.
        room.probed(report([6.0; 6], Some(MESH)), &GRID, &MESH);
        assert_eq!(room.reached(), Sides::ZERO);
        // If there is no solid at all, no room is needed.
        room.probed(report([6.0; 6], None), &GRID, &MESH);
        assert_eq!(room.reached(), Sides::ZERO);
    }

    #[test]
    fn a_side_the_result_reaches_with_all_its_room_is_given_back_and_cut() {
        let mut room = GridRoom::default();
        room.fit(16.0, 0.0);
        // A ground plane under the mesh that no rough look found. All of -y is inside, and the
        // sides are inside below the plane.
        let plane = report([-1.0, -1.0, -1.0, 5.0, -1.0, -1.0], Some(MESH));
        // The sides that it reaches get the most room that a side can have, which is twice the
        // mesh's longest side.
        room.probed(plane, &GRID, &MESH);
        room.fit(16.0, 0.0);
        assert_eq!(faces(room.reached()), [32.0, 32.0, 32.0, 0.0, 32.0, 32.0]);
        assert_eq!(room.cut(), [false; 6]);
        // The plane reaches them even with that room. The room is given back, and they are cut
        // for as long as the plane is there.
        let cut = [true, true, true, false, true, true];
        for _ in 0..2 {
            room.probed(plane, &GRID, &MESH);
            room.fit(16.0, 0.0);
            assert_eq!(room.reached(), Sides::ZERO);
            assert_eq!(room.applied(), Some(Sides::ZERO));
            assert_eq!(room.cut(), cut);
        }
        // A side is only enlarged like this once for the same steps. If the solid leaves it and
        // reaches it again, it is cut again.
        room.probed(report([5.0; 6], Some(MESH)), &GRID, &MESH);
        assert_eq!(room.cut(), [false; 6]);
        room.probed(plane, &GRID, &MESH);
        assert_eq!(room.reached(), Sides::ZERO);
        assert_eq!(room.cut(), cut);
    }

    /// If no rough look can be made at new steps, the cut sides are found again: a side that was
    /// cut for the old steps may grow.
    #[test]
    fn a_failed_look_finds_cut_sides_afresh() {
        let mut room = GridRoom::default();
        room.set_steps(1);
        room.rough(
            &rough_look([-1.0, 5.0, 5.0, 5.0, 5.0, 5.0], Some(MESH)),
            &[],
            &MESH,
            0.0,
        );
        assert!(room.cut()[0]);
        room.probed(
            report([-1.0, 5.0, 5.0, 5.0, 5.0, 5.0], Some(MESH)),
            &GRID,
            &MESH,
        );
        assert!(room.cut()[0], "the same steps leave it cut");
        room.set_steps(2);
        room.look_failed();
        room.probed(
            report([-1.0, 5.0, 5.0, 5.0, 5.0, 5.0], Some(MESH)),
            &GRID,
            &MESH,
        );
        assert!(!room.cut()[0]);
        assert_eq!(room.reached().face(0), 32.0);
    }

    /// A part just outside the grid, with no voxel inside it, is reported, but the grid does not
    /// grow for it. Values outside the solid could also come from the grid itself.
    #[test]
    fn a_side_the_field_heads_past_is_reported_not_grown() {
        let mut room = GridRoom::default();
        room.fit(16.0, 0.0);
        // The field heads below zero half a voxel past +x.
        let mut heading = report([5.0, 0.25, 5.0, 5.0, 5.0, 5.0], Some(MESH));
        heading.past[1] = -0.25;
        room.probed(heading, &GRID, &MESH);
        assert_eq!(room.reached(), Sides::ZERO);
        assert_eq!(room.heads_past(), [false, true, false, false, false, false]);
        assert_eq!(room.cut(), [false; 6]);
        // This is no longer reported once the field does not head there any more.
        room.probed(report([5.0; 6], Some(MESH)), &GRID, &MESH);
        assert_eq!(room.heads_past(), [false; 6]);
        // If the solid reaches a face, the side grows and is not reported.
        let mut reached = report([5.0, -0.5, 5.0, 5.0, 5.0, 5.0], Some(MESH));
        reached.past[1] = -1.0;
        room.probed(reached, &GRID, &MESH);
        assert_eq!(room.heads_past(), [false; 6]);
        assert_eq!(room.reached().face(1), 32.0);
    }

    /// What a rough look finds for a result that fills `solid` and whose lowest corner value on
    /// each face is `lowest`.
    fn rough_look(lowest: [f32; 6], solid: Option<Aabb>) -> CornerExtent {
        CornerExtent {
            lowest,
            solid,
            near: solid,
        }
    }

    #[test]
    fn the_room_follows_a_rough_look() {
        let mut room = GridRoom::default();
        room.set_steps(1);
        // The solid goes 1.5 past the mesh on +y, and leaves the box on -x.
        let solid = Aabb::new(Vec3::new(-40.0, 0.0, 0.0), Vec3::new(16.0, 17.5, 16.0));
        room.rough(
            &rough_look([-2.0, 5.0, 3.0, 0.5, 9.0, 1.5], Some(solid)),
            &[],
            &MESH,
            0.0,
        );
        assert_eq!(faces(room.reached()), [0.0, 0.0, 0.0, 1.5, 0.0, 0.0]);
        assert_eq!(room.cut(), [true, false, false, false, false, false]);
        // The room was set as soon as the look arrived, so there is nothing left to change.
        assert!(!room.fit(16.0, 0.0));
        assert_eq!(
            faces(room.applied().unwrap()),
            [0.0, 0.0, 0.0, 2.0, 0.0, 0.0]
        );
    }

    /// The check of the faces after a run continues from the room that the look set. A side
    /// where the look found no end stays cut and does not grow, and a side that reaches further
    /// than the look saw does grow.
    #[test]
    fn checks_after_a_rough_look_go_on_from_it() {
        let mut room = GridRoom::default();
        room.set_steps(1);
        let plane = [-1.0, -1.0, -1.0, 5.0, -1.0, -1.0];
        room.rough(&rough_look(plane, Some(MESH)), &[], &MESH, 0.0);
        room.fit(16.0, 0.0);
        room.probed(
            report([-0.5, -0.5, -0.5, 5.0, -0.5, -0.5], Some(MESH)),
            &GRID,
            &MESH,
        );
        assert_eq!(room.reached(), Sides::ZERO);
        assert_eq!(room.cut(), [true, true, true, false, true, true]);
        // In the run, detail that the look missed reaches +y. That side gets the most room that
        // it can have.
        room.probed(
            report([-0.5, -0.5, -0.5, -0.5, -0.5, -0.5], Some(MESH)),
            &GRID,
            &MESH,
        );
        assert_eq!(room.reached().face(3), 32.0);
    }

    /// If no steps run, the result is the mesh itself. There is no look, no room, and no side is
    /// cut.
    #[test]
    fn steps_without_a_look_leave_the_mesh_alone() {
        let mut room = GridRoom::default();
        room.set_steps(1);
        room.rough(&rough_look([-1.0; 6], Some(MESH)), &[], &MESH, 0.0);
        assert_eq!(room.cut(), [true; 6]);
        room.set_steps(2);
        room.mesh_alone();
        assert_eq!(room.cut(), [false; 6]);
        assert_eq!(room.reached(), Sides::ZERO);
        room.fit(16.0, 0.0);
        assert_eq!(room.applied(), Some(Sides::ZERO));
    }

    /// A step that needs the whole surface of its input keeps the room for it, even if later
    /// steps trim the result to the mesh. This does not apply to a side where the input has no
    /// end.
    #[test]
    fn a_step_keeps_the_room_that_holds_its_input() {
        let mut room = GridRoom::default();
        let wide = Aabb::new(Vec3::splat(-3.0), Vec3::splat(20.0));
        let input = rough_look([-1.0, 5.0, 5.0, 5.0, 5.0, 5.0], Some(wide));
        let trimmed = rough_look([5.0; 6], Some(MESH));
        room.rough(&trimmed, &[input], &MESH, 0.0);
        let held = [0.0, 4.0, 3.0, 4.0, 3.0, 4.0];
        assert_eq!(faces(room.reached()), held);
        assert_eq!(room.cut(), [false; 6]);
        // The check of the result's faces only finds the trimmed solid.
        room.probed(report([5.0; 6], Some(MESH)), &GRID, &MESH);
        assert_eq!(faces(room.reached()), held);
        // When the steps no longer need this room, it is given back.
        room.rough(&trimmed, &[], &MESH, 0.0);
        assert_eq!(room.reached(), Sides::ZERO);
    }
}

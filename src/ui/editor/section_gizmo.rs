//! The handles on the section plane, drawn on top of the model. An arrow goes from the plane's
//! centre towards the side that is cut away. Dragging it slides the plane in the direction that
//! it faces. Two rings around the centre tilt the plane. Dragging one turns the plane around one
//! of its own axes, while its centre stays in place. The camera does not orbit while the pointer
//! is on a handle.

use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use distill_bevy::{SectionPlane, SectionView};

use crate::view::{
    camera::pointer::{CameraView, ViewPointer, ViewPointerTaken},
    source_view::result_is_shown,
};
use handles::{Handles, Part, PlaneAxes};

mod handles;

/// How close the cursor must be to a handle to grab it, in logical pixels.
const GRAB_PIXELS: f32 = 10.0;

/// The group for the lines of the section's handles. They are drawn on top of the model, so that
/// the plane can always be grabbed.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct SectionGizmos;

/// Adds the handles on the section plane.
pub struct SectionGizmoPlugin;

/// The system that moves the section with its handles. Anything else in the view that uses the
/// pointer runs after this, and only gets it if the handles do not need it.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SectionHandles;

impl Plugin for SectionGizmoPlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<SectionGizmos>()
            .add_systems(Startup, configure)
            .add_systems(
                Update,
                drag_section
                    .run_if(result_is_shown)
                    .in_set(SectionHandles)
                    .before(crate::view::camera::CameraControls),
            );
    }
}

fn configure(mut store: ResMut<GizmoConfigStore>) {
    let (config, _) = store.config_mut::<SectionGizmos>();
    config.depth_bias = -1.0;
    config.line.width = 3.0;
}

/// A handle that is being dragged.
#[derive(Clone, Copy, Debug)]
struct Grab {
    /// The plane that the handle is on.
    plane: Entity,
    part: Part,
    drag: Drag,
}

/// The state at the start of a drag. Positions and directions are in the space of the plane's
/// grid.
#[derive(Clone, Copy, Debug)]
enum Drag {
    Slide {
        /// The point on the plane that was closest to the grid's centre when the drag began.
        point: Vec3,
        /// Where the cursor grabbed the arrow, as a distance in the direction that the plane
        /// faces.
        along: f32,
    },
    Tilt {
        /// The point around which the plane turns, and which stays on it.
        centre: Vec3,
        /// The axis around which the plane turns.
        axis: Vec3,
        /// The direction that the plane faced when the drag began.
        direction: Vec3,
        /// Whether the axis points towards the camera. This decides in which direction the plane
        /// turns when the cursor moves around on screen. It does not change during the drag, so
        /// that a ring seen edge-on does not suddenly turn the other way.
        towards_camera: bool,
        /// The angle of the cursor on screen around the plane's centre in the last frame.
        last: f32,
        /// How far the plane has turned since the drag began.
        turned: f32,
    },
}

impl Grab {
    /// Grabs the handle `part` of `handles` with the cursor at `cursor`. Their plane faces
    /// `direction`.
    fn take(
        handles: &Handles,
        part: Part,
        direction: Vec3,
        view: CameraView,
        cursor: Vec2,
    ) -> Option<Self> {
        let drag = match part {
            Part::Arrow => Drag::Slide {
                point: handles.centre,
                along: handles.along_ray(handles.centre, direction, view.ray(cursor)?)?,
            },
            Part::Ring(ring) => {
                let axis = handles.axes[ring];
                let centre = handles.world(handles.centre);
                let world_axis = handles.world_from_grid.affine().transform_vector3(axis);
                Drag::Tilt {
                    centre: handles.centre,
                    axis,
                    direction,
                    towards_camera: world_axis.dot(view.position() - centre) > 0.0,
                    last: screen_angle(cursor - view.on_screen(centre)?),
                    turned: 0.0,
                }
            }
        };
        Some(Self {
            plane: handles.plane,
            part,
            drag,
        })
    }

    /// Moves `section` along with the handle that is being dragged, now that the cursor is at
    /// `cursor`.
    fn follow(
        &mut self,
        handles: &Handles,
        section: &mut SectionView,
        view: CameraView,
        cursor: Vec2,
    ) -> Option<()> {
        match &mut self.drag {
            // Measure from where the drag began, and not from the plane's current centre. The
            // centre moves during the drag, so each movement would affect the next one.
            Drag::Slide { point, along } => {
                let direction = section.direction;
                let now = handles.along_ray(*point, direction, view.ray(cursor)?)?;
                section.position =
                    section.position_through(&handles.grid, *point + direction * (now - *along));
            }
            Drag::Tilt {
                centre,
                axis,
                direction,
                towards_camera,
                last,
                turned,
            } => {
                let now = screen_angle(cursor - view.on_screen(handles.world(*centre))?);
                *turned += turn_for(wrap_angle(now - *last), *towards_camera);
                *last = now;
                section.direction =
                    (Quat::from_axis_angle(*axis, *turned) * *direction).normalize();
                section.position = section.position_through(&handles.grid, *centre);
            }
        }
        Some(())
    }
}

/// Draws the handles of each section plane, and moves or tilts the section while one of them is
/// dragged.
#[allow(clippy::too_many_arguments)]
fn drag_section(
    mut section: ResMut<SectionView>,
    planes: Query<(Entity, &SectionPlane, &ChildOf)>,
    targets: Query<&GlobalTransform>,
    pointer: ViewPointer,
    buttons: Res<ButtonInput<MouseButton>>,
    mut taken: ResMut<ViewPointerTaken>,
    mut gizmos: Gizmos<SectionGizmos>,
    mut grab: Local<Option<Grab>>,
    mut axes: Local<Option<PlaneAxes>>,
) {
    taken.0 = false;
    if !section.enabled {
        *grab = None;
        return;
    }
    if !buttons.pressed(MouseButton::Left) {
        *grab = None;
    }

    let direction = section.direction;
    let plane_axes = axes.map_or_else(|| PlaneAxes::new(direction), |axes| axes.follow(direction));
    *axes = Some(plane_axes);
    let handles: Vec<Handles> = planes
        .iter()
        .filter_map(|(entity, plane, child_of)| {
            let world_from_grid = *targets.get(child_of.parent()).ok()?;
            Some(Handles::new(
                entity,
                plane.grid,
                world_from_grid,
                &section,
                plane_axes,
            ))
        })
        .collect();

    let view = pointer.view();
    let cursor = pointer.cursor();
    let hovered = cursor
        .filter(|_| grab.is_none() && pointer.is_over_view())
        .and_then(|cursor| nearest(&handles, direction, view, cursor));
    if let (Some((handles, part)), Some(cursor)) = (hovered, cursor)
        && buttons.just_pressed(MouseButton::Left)
    {
        *grab = Grab::take(handles, part, direction, view, cursor);
    }
    if let (Some(grab), Some(cursor)) = (grab.as_mut(), cursor)
        && let Some(handles) = handles.iter().find(|handles| handles.plane == grab.plane)
    {
        let mut changed = *section;
        grab.follow(handles, &mut changed, view, cursor);
        section.set_if_neq(changed);
    }

    taken.0 = hovered.is_some() || grab.is_some();
    let hot = hovered
        .map(|(handles, part)| (handles.plane, part))
        .or(grab.map(|grab| (grab.plane, grab.part)));
    for handles in &handles {
        let hot = hot.filter(|(plane, _)| *plane == handles.plane);
        handles.draw(&mut gizmos, direction, hot.map(|(_, part)| part));
    }
}

/// The handle under `cursor`, or the closest one if there are several.
fn nearest<'a>(
    handles: &'a [Handles],
    direction: Vec3,
    view: CameraView,
    cursor: Vec2,
) -> Option<(&'a Handles, Part)> {
    handles
        .iter()
        .flat_map(|handles| Part::ALL.map(|part| (handles, part)))
        .filter_map(|(handles, part)| {
            let distance = handles.distance_to(part, direction, view, cursor)?;
            (distance <= GRAB_PIXELS).then_some((handles, part, distance))
        })
        .min_by(|(.., a), (.., b)| a.total_cmp(b))
        .map(|(handles, part, _)| (handles, part))
}

/// The angle of `offset` on screen, which goes from the right towards the bottom.
fn screen_angle(offset: Vec2) -> f32 {
    offset.y.atan2(offset.x)
}

/// `angle`, brought into the range from -π to π, so that a small movement across the jump in the
/// angle is still a small change.
fn wrap_angle(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

/// How far to turn the plane around the ring's axis when the cursor turns by `on_screen`. Seen
/// from the side that the axis points to, a positive turn around it is anticlockwise. On screen,
/// y goes downwards, so the angle gets smaller.
fn turn_for(on_screen: f32, towards_camera: bool) -> f32 {
    if towards_camera {
        -on_screen
    } else {
        on_screen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_across_the_seam_is_small() {
        let step = wrap_angle(-PI + 0.1 - (PI - 0.1));
        assert!((step - 0.2).abs() < 1e-5);
    }

    #[test]
    fn turning_the_cursor_turns_the_plane_the_way_it_looks() {
        // The camera looks down -Z, so x on screen is x in the world, and y on screen is -y in
        // the world. The ring is around +Z, which points towards the camera. If the cursor turns
        // from the right of the screen to the top, the plane's X must move towards Y.
        let on_screen = wrap_angle(screen_angle(vec2(0.0, -1.0)) - screen_angle(vec2(1.0, 0.0)));
        let turned = Quat::from_axis_angle(Vec3::Z, turn_for(on_screen, true)) * Vec3::X;
        assert!(turned.abs_diff_eq(Vec3::Y, 1e-6));
        // Seen from behind, the same ring turns the other way.
        let turned = Quat::from_axis_angle(-Vec3::Z, turn_for(on_screen, false)) * Vec3::X;
        assert!(turned.abs_diff_eq(Vec3::Y, 1e-6));
    }
}

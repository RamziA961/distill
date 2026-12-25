//! Handles on the section plane, drawn over the model: an arrow from the plane's centre
//! towards the side cut away, which a drag slides along the way the plane faces, and two
//! rings around the centre, which a drag turns about the plane's own axes to tilt it. The
//! plane stays through the same point as it tilts. The camera does not orbit while the
//! pointer is on a handle.

use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use distill_bevy::{SectionPlane, SectionView};

use crate::{
    camera::pointer::{CameraView, ViewPointer, ViewPointerTaken},
    source_view::result_is_shown,
};
use handles::{Handles, Part, PlaneAxes};

mod handles;

/// How near the cursor must come to a handle to take it, in logical pixels.
const GRAB_PIXELS: f32 = 10.0;

/// The section handles' lines: drawn over the model, so the plane can be grabbed wherever
/// it is.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct SectionGizmos;

pub struct SectionGizmoPlugin;

/// The system that moves the section with its handles. What else takes the pointer in the
/// view runs after, and gives way to it.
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
                    .before(crate::camera::CameraControls),
            );
    }
}

fn configure(mut store: ResMut<GizmoConfigStore>) {
    let (config, _) = store.config_mut::<SectionGizmos>();
    config.depth_bias = -1.0;
    config.line.width = 3.0;
}

/// A handle being dragged.
#[derive(Clone, Copy, Debug)]
struct Grab {
    /// The plane it is on.
    plane: Entity,
    part: Part,
    drag: Drag,
}

/// What a drag started from. Positions and directions are in the plane's grid space.
#[derive(Clone, Copy, Debug)]
enum Drag {
    Slide {
        /// The point on the plane nearest the grid's centre, when the drag began.
        point: Vec3,
        /// Where along the way the plane faces the cursor took the arrow.
        along: f32,
    },
    Tilt {
        /// The point the plane turns about and stays through.
        centre: Vec3,
        /// The axis it turns about.
        axis: Vec3,
        /// The way the plane faced when the drag began.
        direction: Vec3,
        /// Whether the axis points towards the camera, which decides which way a turn of
        /// the cursor on screen turns the plane. Fixed for the drag, so a ring seen edge-on
        /// does not swap ways halfway.
        towards_camera: bool,
        /// The cursor's angle on screen around the plane's centre, last frame.
        last: f32,
        /// How far the plane has turned since the drag began.
        turned: f32,
    },
}

impl Grab {
    /// Takes handle `part` of `handles`, whose plane faces `direction`, at `cursor`.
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

    /// Moves `section` as the cursor, now at `cursor`, drags the handle.
    fn follow(
        &mut self,
        handles: &Handles,
        section: &mut SectionView,
        view: CameraView,
        cursor: Vec2,
    ) -> Option<()> {
        match &mut self.drag {
            // Measured from where the drag began, not from the plane's centre now: that
            // moves with the drag, and measuring from it would feed each move into the next.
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

/// Draws each section plane's handles, and moves or tilts the section while one is dragged.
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

/// The handle under `cursor`, the nearest if several are.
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

/// The angle of `offset` on screen, from the right towards the bottom.
fn screen_angle(offset: Vec2) -> f32 {
    offset.y.atan2(offset.x)
}

/// `angle` brought into -π..π, so a step across the angle's seam is a small step.
fn wrap_angle(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

/// How far the plane turns about the ring's axis for a turn of the cursor on screen.
/// Seen from the side the axis points to, a positive turn about it is anticlockwise; on
/// screen, whose y runs down, that is a falling angle.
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
        // Seen down -Z, with screen x along world x and screen y along world -y, a ring
        // about +Z (towards the camera): the cursor turned from screen right to screen top
        // must take the plane's X towards Y.
        let on_screen = wrap_angle(screen_angle(vec2(0.0, -1.0)) - screen_angle(vec2(1.0, 0.0)));
        let turned = Quat::from_axis_angle(Vec3::Z, turn_for(on_screen, true)) * Vec3::X;
        assert!(turned.abs_diff_eq(Vec3::Y, 1e-6));
        // The same ring seen from behind turns the other way.
        let turned = Quat::from_axis_angle(-Vec3::Z, turn_for(on_screen, false)) * Vec3::X;
        assert!(turned.abs_diff_eq(Vec3::Y, 1e-6));
    }
}

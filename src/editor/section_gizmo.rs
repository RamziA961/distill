//! Handles on the section plane, drawn over the model: an arrow from the plane's centre
//! towards the side cut away, which a drag slides along the way the plane faces, and two
//! rings around the centre, which a drag turns about the plane's own axes to tilt it. The
//! plane stays through the same point as it tilts. The camera does not orbit while the
//! pointer is on a handle.

use std::f32::consts::{PI, TAU};

use bevy::{prelude::*, window::PrimaryWindow};
use bevy_egui::input::EguiWantsInput;
use distill_bevy::{SectionPlane, SectionView};
use distill_core::SdfGrid;

use crate::camera::{
    marker::CameraMarkerPrimary,
    systems::controls::{ViewPointerTaken, pointer_over_view},
};

/// The arrow's length, as a share of the grid's side.
const ARROW_LENGTH: f32 = 0.3;

/// The rings' radius, as a share of the grid's side.
const RING_RADIUS: f32 = 0.2;

/// Straight pieces each ring is drawn and picked with.
const RING_SEGMENTS: usize = 48;

/// How near the cursor must come to a handle to take it, in logical pixels.
const GRAB_PIXELS: f32 = 10.0;

const ARROW_COLOR: Color = Color::srgb(1.0, 0.8, 0.1);
const RING_COLOR: Color = Color::srgb(0.3, 0.8, 1.0);
const HOT_COLOR: Color = Color::WHITE;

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
                    .in_set(SectionHandles)
                    .before(crate::camera::plugin::CameraControls),
            );
    }
}

fn configure(mut store: ResMut<GizmoConfigStore>) {
    let (config, _) = store.config_mut::<SectionGizmos>();
    config.depth_bias = -1.0;
    config.line.width = 3.0;
}

/// A handle on one plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Arrow,
    /// The ring that turns the plane about its first or second axis.
    Ring(usize),
}

/// A handle being dragged, with what it started from. Positions and directions are in the
/// plane's grid space.
#[derive(Clone, Copy, Debug)]
enum Grab {
    Slide {
        plane: Entity,
        /// The point on the plane nearest the grid's centre, when the drag began.
        point: Vec3,
        /// Where along the way the plane faces the cursor took the arrow.
        along: f32,
    },
    Tilt {
        plane: Entity,
        /// The ring taken.
        ring: usize,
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
    fn plane(&self) -> Entity {
        match *self {
            Self::Slide { plane, .. } | Self::Tilt { plane, .. } => plane,
        }
    }
}

/// One plane's handles, in its grid's space.
struct Handles {
    plane: Entity,
    grid: SdfGrid,
    /// Maps the grid's space to the world.
    world_from_grid: GlobalTransform,
    centre: Vec3,
    arrow_end: Vec3,
    /// The plane's own two axes, square to the way it faces and to each other.
    axes: [Vec3; 2],
    radius: f32,
}

impl Handles {
    /// The two directions that span the ring turning about axis `ring`, in the order that
    /// turns from the first towards the second.
    fn ring_span(&self, ring: usize, direction: Vec3) -> (Vec3, Vec3) {
        let axis = self.axes[ring];
        (direction, axis.cross(direction))
    }

    /// The points of ring `ring`, closed, in the grid's space.
    fn ring_points(&self, ring: usize, direction: Vec3) -> Vec<Vec3> {
        let (first, second) = self.ring_span(ring, direction);
        (0..=RING_SEGMENTS)
            .map(|i| {
                let angle = TAU * i as f32 / RING_SEGMENTS as f32;
                self.centre + self.radius * (angle.cos() * first + angle.sin() * second)
            })
            .collect()
    }
}

/// The plane's own two axes, square to the way it faces and to each other, kept from frame
/// to frame.
#[derive(Clone, Copy, Debug)]
struct PlaneAxes {
    /// The way the plane faced when these were worked out.
    direction: Vec3,
    axes: [Vec3; 2],
}

impl PlaneAxes {
    /// Axes for a plane facing `direction`, with nothing to keep them in step with.
    fn new(direction: Vec3) -> Self {
        let reference = if direction.y.abs() < 0.9 {
            Vec3::Y
        } else {
            Vec3::X
        };
        Self::from_first(direction, reference.cross(direction))
    }

    /// Axes for a plane facing `direction` whose first axis is `first`, or as near as is
    /// square to `direction`.
    fn from_first(direction: Vec3, first: Vec3) -> Self {
        match first.reject_from_normalized(direction).try_normalize() {
            Some(first) => Self {
                direction,
                axes: [first, direction.cross(first)],
            },
            None => Self::new(direction),
        }
    }

    /// The axes for the plane facing `direction` now: these, turned the shortest way from
    /// the direction they were for. A tilt about a ring leaves that ring's axis where it
    /// was, so the rings stay put while one is turned and after it is let go.
    fn follow(self, direction: Vec3) -> Self {
        if self.direction == direction {
            return self;
        }
        let turn = Quat::from_rotation_arc(self.direction, direction);
        Self::from_first(direction, turn * self.axes[0])
    }
}

/// Draws each section plane's handles, and moves or tilts the section while one is dragged.
#[allow(clippy::too_many_arguments)]
fn drag_section(
    mut section: ResMut<SectionView>,
    planes: Query<(Entity, &SectionPlane, &ChildOf)>,
    targets: Query<&GlobalTransform>,
    camera: Single<(&Camera, &GlobalTransform), With<CameraMarkerPrimary>>,
    window: Single<&Window, With<PrimaryWindow>>,
    buttons: Res<ButtonInput<MouseButton>>,
    egui: Res<EguiWantsInput>,
    mut taken: ResMut<ViewPointerTaken>,
    mut gizmos: Gizmos<SectionGizmos>,
    mut grab: Local<Option<Grab>>,
    mut axes: Local<Option<PlaneAxes>>,
) {
    let (camera, camera_transform) = *camera;
    taken.0 = false;
    if !section.enabled {
        *grab = None;
        return;
    }
    if grab.is_some() && !buttons.pressed(MouseButton::Left) {
        *grab = None;
    }

    let direction = section.direction;
    let plane_axes = axes.map_or_else(|| PlaneAxes::new(direction), |axes| axes.follow(direction));
    *axes = Some(plane_axes);
    let handles: Vec<Handles> = planes
        .iter()
        .filter_map(|(entity, plane, child_of)| {
            let world_from_grid = *targets.get(child_of.parent()).ok()?;
            let centre = section.point(&plane.grid);
            let side = plane.grid.extent().max_element();
            Some(Handles {
                plane: entity,
                grid: plane.grid,
                world_from_grid,
                centre,
                arrow_end: centre + section.cut_normal() * side * ARROW_LENGTH,
                axes: plane_axes.axes,
                radius: side * RING_RADIUS,
            })
        })
        .collect();

    let cursor = window.cursor_position();
    // The cursor's ray in a plane's grid space.
    let ray = |handles: &Handles, cursor: Vec2| {
        let ray = camera.viewport_to_world(camera_transform, cursor).ok()?;
        let grid_from_world = handles.world_from_grid.affine().inverse();
        Some((
            grid_from_world.transform_point3(ray.origin),
            grid_from_world.transform_vector3(*ray.direction),
        ))
    };

    // The handle under the cursor, the nearest if several are.
    let hovered = cursor
        .filter(|_| grab.is_none() && pointer_over_view(&window, camera, &egui))
        .and_then(|cursor| {
            let mut nearest: Option<(Entity, Part, f32)> = None;
            for handles in &handles {
                let on_screen = |point: Vec3| {
                    camera
                        .world_to_viewport(
                            camera_transform,
                            handles.world_from_grid.transform_point(point),
                        )
                        .ok()
                };
                let mut consider = |part: Part, points: &[Vec3]| {
                    let screen: Option<Vec<Vec2>> = points.iter().map(|&p| on_screen(p)).collect();
                    let Some(screen) = screen else { return };
                    let distance = screen
                        .windows(2)
                        .map(|pair| distance_to_segment(cursor, pair[0], pair[1]))
                        .fold(f32::INFINITY, f32::min);
                    if distance <= GRAB_PIXELS && nearest.is_none_or(|(_, _, d)| distance < d) {
                        nearest = Some((handles.plane, part, distance));
                    }
                };
                consider(Part::Arrow, &[handles.centre, handles.arrow_end]);
                for ring in 0..2 {
                    consider(Part::Ring(ring), &handles.ring_points(ring, direction));
                }
            }
            nearest.map(|(plane, part, _)| (plane, part))
        });

    // Takes the handle under the cursor.
    if let (Some((plane, part)), Some(cursor)) = (hovered, cursor)
        && buttons.just_pressed(MouseButton::Left)
        && let Some(handles) = handles.iter().find(|handles| handles.plane == plane)
        && let Some((origin, towards)) = ray(handles, cursor)
    {
        *grab = match part {
            Part::Arrow => {
                closest_along_line(handles.centre, direction, origin, towards).map(|along| {
                    Grab::Slide {
                        plane,
                        point: handles.centre,
                        along,
                    }
                })
            }
            Part::Ring(ring) => {
                let axis = handles.axes[ring];
                let world_centre = handles.world_from_grid.transform_point(handles.centre);
                let world_axis = handles.world_from_grid.affine().transform_vector3(axis);
                let towards_camera =
                    world_axis.dot(camera_transform.translation() - world_centre) > 0.0;
                camera
                    .world_to_viewport(camera_transform, world_centre)
                    .ok()
                    .map(|on_screen| Grab::Tilt {
                        plane,
                        ring,
                        centre: handles.centre,
                        axis,
                        direction,
                        towards_camera,
                        last: screen_angle(cursor - on_screen),
                        turned: 0.0,
                    })
            }
        };
    }

    // Follows the cursor with the handle taken.
    if let Some(grabbed) = grab.as_mut()
        && let Some(cursor) = cursor
        && let Some(handles) = handles.iter().find(|h| h.plane == grabbed.plane())
        && let Some((origin, towards)) = ray(handles, cursor)
    {
        let grid = &handles.grid;
        let mut changed = *section;
        match grabbed {
            Grab::Slide { point, along, .. } => {
                let (point, along) = (*point, *along);
                // Measured from where the drag began, not from the plane's centre now: that
                // moves with the drag, and measuring from it would feed each move into the next.
                if let Some(now) = closest_along_line(point, direction, origin, towards) {
                    changed.position =
                        section.position_through(grid, point + direction * (now - along));
                }
            }
            Grab::Tilt {
                centre,
                axis,
                direction: start,
                towards_camera,
                last,
                turned,
                ..
            } => {
                let world_centre = handles.world_from_grid.transform_point(*centre);
                if let Ok(on_screen) = camera.world_to_viewport(camera_transform, world_centre) {
                    let now = screen_angle(cursor - on_screen);
                    *turned += turn_for(wrap_angle(now - *last), *towards_camera);
                    *last = now;
                    changed.direction =
                        (Quat::from_axis_angle(*axis, *turned) * *start).normalize();
                    changed.position = changed.position_through(grid, *centre);
                }
            }
        }
        if *section != changed {
            *section = changed;
        }
    }

    taken.0 = hovered.is_some() || grab.is_some();
    for handles in &handles {
        let hot = |part: Part| {
            hovered == Some((handles.plane, part))
                || grab.is_some_and(|grabbed| {
                    grabbed.plane() == handles.plane
                        && match grabbed {
                            Grab::Slide { .. } => part == Part::Arrow,
                            Grab::Tilt { ring, .. } => part == Part::Ring(ring),
                        }
                })
        };
        let world = |point: Vec3| handles.world_from_grid.transform_point(point);
        gizmos.arrow(
            world(handles.centre),
            world(handles.arrow_end),
            if hot(Part::Arrow) {
                HOT_COLOR
            } else {
                ARROW_COLOR
            },
        );
        for ring in 0..2 {
            gizmos.linestrip(
                handles.ring_points(ring, direction).into_iter().map(world),
                if hot(Part::Ring(ring)) {
                    HOT_COLOR
                } else {
                    RING_COLOR
                },
            );
        }
    }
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

/// How far `point` is from the segment from `a` to `b`.
fn distance_to_segment(point: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 {
        ((point - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    point.distance(a + ab * t)
}

/// How far along the line through `origin` in the unit direction `axis` it passes nearest the
/// ray from `ray_origin` along `ray_direction`, or `None` when they are parallel, as when
/// the axis points at the camera.
fn closest_along_line(
    origin: Vec3,
    axis: Vec3,
    ray_origin: Vec3,
    ray_direction: Vec3,
) -> Option<f32> {
    let between = origin - ray_origin;
    let b = axis.dot(ray_direction);
    let c = ray_direction.length_squared();
    let d = axis.dot(between);
    let e = ray_direction.dot(between);
    let denominator = c - b * b;
    (denominator > 1e-6 * c).then(|| (b * e - c * d) / denominator)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_beside_a_segment_is_as_far_as_its_foot() {
        let distance = distance_to_segment(vec2(5.0, 3.0), vec2(0.0, 0.0), vec2(10.0, 0.0));
        assert_eq!(distance, 3.0);
    }

    #[test]
    fn a_point_past_a_segment_is_as_far_as_its_end() {
        let distance = distance_to_segment(vec2(13.0, 4.0), vec2(0.0, 0.0), vec2(10.0, 0.0));
        assert_eq!(distance, 5.0);
    }

    #[test]
    fn a_ray_across_the_axis_meets_it_where_it_crosses() {
        // The axis is X through the origin; the ray comes down through x = 2.
        let along = closest_along_line(Vec3::ZERO, Vec3::X, vec3(2.0, 5.0, 1.0), -Vec3::Y);
        assert_eq!(along, Some(2.0));
    }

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

    #[test]
    fn a_plane_s_axes_are_square_to_it_and_each_other() {
        for direction in [Vec3::X, Vec3::Y, Vec3::Z, vec3(1.0, 2.0, -0.5).normalize()] {
            let [first, second] = PlaneAxes::new(direction).axes;
            assert!(first.dot(direction).abs() < 1e-6);
            assert!(second.dot(direction).abs() < 1e-6);
            assert!(first.dot(second).abs() < 1e-6);
            assert!((first.length() - 1.0).abs() < 1e-6 && (second.length() - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn tilting_about_an_axis_leaves_that_axis_where_it_was() {
        let start = PlaneAxes::new(vec3(1.0, 0.5, 0.2).normalize());
        for ring in 0..2 {
            let axis = start.axes[ring];
            let tilted = Quat::from_axis_angle(axis, 0.7) * start.direction;
            let followed = start.follow(tilted);
            assert!(
                followed.axes[ring].abs_diff_eq(axis, 1e-5),
                "ring {ring} moved"
            );
        }
    }

    #[test]
    fn axes_that_follow_stay_square_to_the_plane() {
        let mut axes = PlaneAxes::new(Vec3::X);
        for direction in [vec3(1.0, 1.0, 0.0), Vec3::Y, vec3(-0.3, 0.2, 1.0), -Vec3::Y] {
            let direction = direction.normalize();
            axes = axes.follow(direction);
            let [first, second] = axes.axes;
            assert!(first.dot(direction).abs() < 1e-5 && second.dot(direction).abs() < 1e-5);
            assert!(first.dot(second).abs() < 1e-5);
        }
    }

    #[test]
    fn a_ray_along_the_axis_meets_it_nowhere() {
        let along = closest_along_line(Vec3::ZERO, Vec3::X, vec3(0.0, 1.0, 0.0), Vec3::X);
        assert_eq!(along, None);
    }
}

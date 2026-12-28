//! The shapes of the section's handles: where each is on its plane, how far the cursor is from
//! it, and how it is drawn.

use std::f32::consts::TAU;

use bevy::prelude::*;
use distill_bevy::SectionView;
use distill_core::SdfGrid;

use super::SectionGizmos;
use crate::view::camera::pointer::CameraView;

/// The length of the arrow, as a fraction of the grid's side.
const ARROW_LENGTH: f32 = 0.3;

/// The radius of the rings, as a fraction of the grid's side.
const RING_RADIUS: f32 = 0.2;

/// The number of straight pieces that make up each ring, both for drawing and for grabbing it.
const RING_SEGMENTS: usize = 48;

const ARROW_COLOR: Color = Color::srgb(1.0, 0.8, 0.1);
const RING_COLOR: Color = Color::srgb(0.3, 0.8, 1.0);
const HOT_COLOR: Color = Color::WHITE;

/// A handle of a plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Arrow,
    /// The ring that turns the plane around its first or second axis.
    Ring(usize),
}

impl Part {
    pub(super) const ALL: [Self; 3] = [Self::Arrow, Self::Ring(0), Self::Ring(1)];
}

/// The handles of a plane, in the space of its grid.
pub(super) struct Handles {
    pub(super) plane: Entity,
    pub(super) grid: SdfGrid,
    /// Converts from the grid's space to the world.
    pub(super) world_from_grid: GlobalTransform,
    pub(super) centre: Vec3,
    arrow_end: Vec3,
    /// The plane's own two axes. They are perpendicular to the direction that it faces and to
    /// each other.
    pub(super) axes: [Vec3; 2],
    radius: f32,
}

impl Handles {
    /// The handles of `plane`, which shows `section` on `grid` and has these `axes`.
    pub(super) fn new(
        plane: Entity,
        grid: SdfGrid,
        world_from_grid: GlobalTransform,
        section: &SectionView,
        axes: PlaneAxes,
    ) -> Self {
        let centre = section.point(&grid);
        let side = grid.extent().max_element();
        Self {
            plane,
            grid,
            world_from_grid,
            centre,
            arrow_end: centre + section.cut_normal() * side * ARROW_LENGTH,
            axes: axes.axes,
            radius: side * RING_RADIUS,
        }
    }

    /// Converts `point` from the grid's space to the world.
    pub(super) fn world(&self, point: Vec3) -> Vec3 {
        self.world_from_grid.transform_point(point)
    }

    /// How far along a line it is to the point closest to `ray`, which is in the world. The line
    /// goes through `origin` in the unit direction `axis`, both in the grid's space.
    pub(super) fn along_ray(&self, origin: Vec3, axis: Vec3, ray: Ray3d) -> Option<f32> {
        let grid_from_world = self.world_from_grid.affine().inverse();
        closest_along_line(
            origin,
            axis,
            grid_from_world.transform_point3(ray.origin),
            grid_from_world.transform_vector3(*ray.direction),
        )
    }

    /// How far `cursor` is from the handle `part` on screen, if all of the handle is in view.
    pub(super) fn distance_to(
        &self,
        part: Part,
        direction: Vec3,
        view: CameraView,
        cursor: Vec2,
    ) -> Option<f32> {
        let points = self
            .points(part, direction)
            .into_iter()
            .map(|point| view.on_screen(self.world(point)))
            .collect::<Option<Vec<Vec2>>>()?;
        points
            .windows(2)
            .map(|pair| distance_to_segment(cursor, pair[0], pair[1]))
            .min_by(f32::total_cmp)
    }

    /// Draws the handles. `hot`, the one that is under the cursor or being dragged, is
    /// highlighted.
    pub(super) fn draw(
        &self,
        gizmos: &mut Gizmos<SectionGizmos>,
        direction: Vec3,
        hot: Option<Part>,
    ) {
        for part in Part::ALL {
            let color = match part {
                _ if hot == Some(part) => HOT_COLOR,
                Part::Arrow => ARROW_COLOR,
                Part::Ring(_) => RING_COLOR,
            };
            let points = self.points(part, direction);
            match (part, &points[..]) {
                (Part::Arrow, &[start, end]) => {
                    gizmos.arrow(self.world(start), self.world(end), color);
                }
                _ => gizmos.linestrip(points.iter().map(|&point| self.world(point)), color),
            }
        }
    }

    /// The points that make up `part`, in the grid's space.
    fn points(&self, part: Part, direction: Vec3) -> Vec<Vec3> {
        match part {
            Part::Arrow => vec![self.centre, self.arrow_end],
            Part::Ring(ring) => self.ring_points(ring, direction),
        }
    }

    /// The points of the ring number `ring`, as a closed line, in the grid's space.
    fn ring_points(&self, ring: usize, direction: Vec3) -> Vec<Vec3> {
        let (first, second) = (direction, self.axes[ring].cross(direction));
        (0..=RING_SEGMENTS)
            .map(|i| {
                let angle = TAU * i as f32 / RING_SEGMENTS as f32;
                self.centre + self.radius * (angle.cos() * first + angle.sin() * second)
            })
            .collect()
    }
}

/// The plane's own two axes, kept from frame to frame. They are perpendicular to the direction
/// that the plane faces and to each other.
#[derive(Clone, Copy, Debug)]
pub(super) struct PlaneAxes {
    /// The direction that the plane faced when these axes were computed.
    direction: Vec3,
    axes: [Vec3; 2],
}

impl PlaneAxes {
    /// New axes for a plane that faces `direction`, without any earlier axes to follow.
    pub(super) fn new(direction: Vec3) -> Self {
        let reference = if direction.y.abs() < 0.9 {
            Vec3::Y
        } else {
            Vec3::X
        };
        Self::from_first(direction, reference.cross(direction))
    }

    /// The axes for a plane that faces `direction`, where the first one is `first`, or as close
    /// to it as is possible for an axis perpendicular to `direction`.
    fn from_first(direction: Vec3, first: Vec3) -> Self {
        match first.reject_from_normalized(direction).try_normalize() {
            Some(first) => Self {
                direction,
                axes: [first, direction.cross(first)],
            },
            None => Self::new(direction),
        }
    }

    /// The axes for the plane, now that it faces `direction`. The old axes are turned the
    /// shortest way from the old direction to the new one. If the plane was tilted with a ring,
    /// the axis of that ring does not change. The rings therefore stay in place while one is
    /// being turned, and after it is released.
    pub(super) fn follow(self, direction: Vec3) -> Self {
        if self.direction == direction {
            return self;
        }
        let turn = Quat::from_rotation_arc(self.direction, direction);
        Self::from_first(direction, turn * self.axes[0])
    }
}

/// How far `point` is from the line segment between `a` and `b`.
fn distance_to_segment(point: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 {
        ((point - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    point.distance(a + ab * t)
}

/// How far along a line it is to the point closest to a ray. The line goes through `origin` in
/// the unit direction `axis`, and the ray starts at `ray_origin` and goes along `ray_direction`.
/// Returns `None` if they are parallel, for example if the axis points at the camera.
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
    (denominator > 1e-6 * c).then_some((b * e - c * d) / denominator)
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
        // The axis is X, through the origin. The ray comes down through x = 2.
        let along = closest_along_line(Vec3::ZERO, Vec3::X, vec3(2.0, 5.0, 1.0), -Vec3::Y);
        assert_eq!(along, Some(2.0));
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

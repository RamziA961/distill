//! The camera's set views: from the front, side and top, and framing everything shown.

use bevy::{camera::primitives::Aabb, prelude::*};

use crate::{
    camera::{
        MainCamera,
        orbit::{MAX_DISTANCE, MIN_DISTANCE, OrbitCamera},
        turn::Turn,
    },
    keymap::Action,
};

/// The front view looks from +Z, where the camera starts, at the result in the middle and,
/// with the `distill-dev` feature, the source mesh to its left; the side view looks from
/// +X, the front view's right.
const FRONT: Vec3 = Vec3::Z;
const SIDE: Vec3 = Vec3::X;
const TOP: Vec3 = Vec3::Y;

/// How much room to leave around what is framed, as a share of its size.
pub(crate) const FRAME_MARGIN: f32 = 1.1;

/// Turns the camera to the front, side and top views, and frames everything shown.
pub(super) fn turn_or_frame(
    mut actions: MessageReader<Action>,
    mut turns: MessageWriter<Turn>,
    camera: Single<(&mut OrbitCamera, &Projection), With<MainCamera>>,
    shown: Query<(&Aabb, &GlobalTransform, &ViewVisibility), With<Mesh3d>>,
) {
    let (mut orbit, projection) = camera.into_inner();
    for action in actions.read() {
        match action {
            Action::ViewFront => {
                turns.write(Turn::From(FRONT));
            }
            Action::ViewSide => {
                turns.write(Turn::From(SIDE));
            }
            Action::ViewTop => {
                turns.write(Turn::From(TOP));
            }
            Action::FrameAll => {
                let boxes = shown
                    .iter()
                    .filter(|(.., visibility)| visibility.get())
                    .map(|(aabb, transform, _)| world_box(aabb, transform));
                let Some((min, max)) = boxes
                    .reduce(|(a_min, a_max), (b_min, b_max)| (a_min.min(b_min), a_max.max(b_max)))
                else {
                    continue;
                };
                let (target, distance) = framing(min, max, projection);
                orbit.target = target;
                orbit.distance = distance.clamp(MIN_DISTANCE, MAX_DISTANCE);
            }
            _ => {}
        }
    }
}

/// Where to aim and how far back to stand for the world-space box from `min` to `max` to
/// fill the view, with a margin.
fn framing(min: Vec3, max: Vec3, projection: &Projection) -> (Vec3, f32) {
    let radius = (max - min).length() / 2.0 * FRAME_MARGIN;
    ((min + max) / 2.0, fit_distance(radius, projection))
}

/// The eight corners of the box from `min` to `max`.
pub(crate) fn corners(min: Vec3, max: Vec3) -> impl Iterator<Item = Vec3> {
    (0..8).map(move |corner| {
        let far = BVec3::new(corner & 1 != 0, corner & 2 != 0, corner & 4 != 0);
        Vec3::select(far, max, min)
    })
}

/// The world-space box around `aabb`, a box in the space of `transform`.
pub(crate) fn world_box(aabb: &Aabb, transform: &GlobalTransform) -> (Vec3, Vec3) {
    corners(aabb.min().into(), aabb.max().into())
        .map(|corner| transform.transform_point(corner))
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(min, max), p| {
            (min.min(p), max.max(p))
        })
}

/// How far from a sphere of `radius` the camera must be for all of it to be in view, both
/// across and up and down.
fn fit_distance(radius: f32, projection: &Projection) -> f32 {
    match projection {
        Projection::Perspective(perspective) => {
            let half_tall = perspective.fov / 2.0;
            let half_wide = (half_tall.tan() * perspective.aspect_ratio).atan();
            radius / half_tall.min(half_wide).sin()
        }
        _ => radius * 3.0,
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;

    fn perspective(fov: f32, aspect_ratio: f32) -> Projection {
        Projection::Perspective(PerspectiveProjection {
            fov,
            aspect_ratio,
            ..default()
        })
    }

    #[test]
    fn a_framed_sphere_touches_the_narrower_edges() {
        let fov = FRAC_PI_2;
        let wide = fit_distance(1.0, &perspective(fov, 2.0));
        assert!((1.0 / wide - (fov / 2.0).sin()).abs() < 1e-5);

        // A tall, narrow view must back off further, to fit the sphere across.
        let narrow = fit_distance(1.0, &perspective(fov, 0.5));
        let half_wide = ((fov / 2.0).tan() * 0.5).atan();
        assert!((1.0 / narrow - half_wide.sin()).abs() < 1e-5);
        assert!(narrow > wide);
    }

    #[test]
    fn the_world_box_follows_the_transform() {
        let aabb = Aabb::from_min_max(Vec3::ZERO, Vec3::ONE);
        let transform =
            GlobalTransform::from(Transform::from_xyz(10.0, 0.0, 0.0).with_scale(Vec3::splat(2.0)));
        let (min, max) = world_box(&aabb, &transform);
        assert!(min.abs_diff_eq(Vec3::new(10.0, 0.0, 0.0), 1e-5));
        assert!(max.abs_diff_eq(Vec3::new(12.0, 2.0, 2.0), 1e-5));
    }
}

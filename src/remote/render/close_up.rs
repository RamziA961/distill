//! Looking closely at one part of a model, from where nothing of it is behind the camera.

use bevy::prelude::*;

use crate::camera::views::{FRAME_MARGIN, corners};

/// How close to its target the camera may stand, in world units.
const NEAREST: f32 = 0.2;

/// How much of the world a picture shows: how far back from its target the camera stands,
/// and how far it sees up and down.
#[derive(Clone, Copy, Debug)]
pub(super) struct Closeup {
    pub(super) distance: f32,
    pub(super) fov: f32,
}

/// How to fill a picture of `aspect_ratio` with the box `part`, aimed at its centre by a
/// camera turned by `rotation`. The camera stands where a lens of `fov` would see all of
/// the box `whole`, so never inside what it holds, and narrows its lens to `part`.
pub(super) fn close_up(
    part: (Vec3, Vec3),
    whole: (Vec3, Vec3),
    rotation: Quat,
    fov: f32,
    aspect_ratio: f32,
) -> Closeup {
    let center = (part.0 + part.1) / 2.0;
    let from_camera = |(min, max): (Vec3, Vec3)| {
        corners(min, max).map(move |corner| rotation.inverse() * (corner - center))
    };
    // How far off the middle a point is, up or down, or across as a share of the width.
    let off_middle = |p: Vec3| p.y.abs().max(p.x.abs() / aspect_ratio) * FRAME_MARGIN;
    let distance = from_camera(whole)
        .chain(from_camera(part))
        .map(|p| p.z + off_middle(p) / (fov / 2.0).tan())
        .fold(NEAREST, f32::max);
    let half_tall = from_camera(part)
        .map(|p| off_middle(p) / (distance - p.z))
        .fold(0.0, f32::max);
    Closeup {
        distance,
        fov: 2.0 * half_tall.atan(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far off the middle of the picture `box`'s furthest corner falls, 1 at its edge.
    fn reach(closeup: Closeup, of: (Vec3, Vec3), target: Vec3, rotation: Quat, aspect: f32) -> f32 {
        corners(of.0, of.1)
            .map(|corner| {
                let p = rotation.inverse() * (corner - target);
                let half_tall = (closeup.fov / 2.0).tan() * (closeup.distance - p.z);
                (p.y.abs() / half_tall).max(p.x.abs() / (half_tall * aspect))
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn a_closeup_fills_the_picture_from_outside_the_whole() {
        let whole = (Vec3::new(-1.0, -3.0, -0.5), Vec3::new(1.0, 3.0, 0.5));
        let part = (Vec3::new(0.5, 2.0, -0.5), Vec3::new(0.7, 2.4, -0.3));
        let edge = 1.0 / FRAME_MARGIN;
        for (yaw, pitch, aspect) in [(0.0, 0.0, 1.0), (0.7, -0.4, 1.5), (3.0, 1.2, 0.5)] {
            let rotation = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
            for part in [whole, part] {
                let closeup = close_up(part, whole, rotation, 0.8, aspect);
                let target = (part.0 + part.1) / 2.0;
                assert!((reach(closeup, part, target, rotation, aspect) - edge).abs() < 1e-3);
                let nearest = corners(whole.0, whole.1)
                    .map(|corner| (rotation.inverse() * (corner - target)).z)
                    .fold(f32::NEG_INFINITY, f32::max);
                assert!(closeup.distance > nearest);
            }
        }
    }
}

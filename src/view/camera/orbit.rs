//! The camera's position: it is some distance away from a target, turned and tilted around it.

use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;

/// How far the camera may tilt up or down from level, in radians, so that it never flips over
/// the top.
pub(super) const PITCH_LIMIT: f32 = FRAC_PI_2 - 0.01;

/// The smallest and the largest distance between the camera and its target, in world units.
pub(super) const MIN_DISTANCE: f32 = 0.2;
pub(super) const MAX_DISTANCE: f32 = 1000.0;

/// A camera that circles around a target point. It looks at `target` from `distance` away,
/// turned by `yaw` around the world's Y axis and tilted by `pitch` around its own X axis. With a
/// negative pitch, it looks down from above.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
}

impl OrbitCamera {
    /// The orbit for which the camera is at `eye` and looks at `target`.
    pub fn looking_from(eye: Vec3, target: Vec3) -> Self {
        let offset = eye - target;
        let distance = offset.length();
        let (yaw, pitch) = if distance > 0.0 {
            (
                offset.x.atan2(offset.z),
                (-offset.y / distance).clamp(-1.0, 1.0).asin(),
            )
        } else {
            (0.0, 0.0)
        };
        Self {
            target,
            distance,
            yaw,
            pitch,
        }
    }

    /// The direction in which the camera looks.
    pub fn rotation(&self) -> Quat {
        Quat::from_euler(EulerRot::YXZ, self.yaw, self.pitch, 0.0)
    }

    /// Where the camera is.
    pub fn eye(&self) -> Vec3 {
        self.target + self.rotation() * Vec3::Z * self.distance
    }

    /// The transform that puts the camera there.
    pub fn transform(&self) -> Transform {
        Transform::from_translation(self.eye()).with_rotation(self.rotation())
    }

    /// Turns the camera around the target by `yaw` and `pitch`, in radians. The tilt stays
    /// within [`PITCH_LIMIT`].
    pub fn orbit(&mut self, yaw: f32, pitch: f32) {
        self.yaw = (self.yaw + yaw).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch + pitch).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    }

    /// The same orbit, with its tilt limited to [`PITCH_LIMIT`].
    pub(super) fn tilted(mut self) -> Self {
        self.orbit(0.0, 0.0);
        self
    }

    /// Moves the camera and its target together by `offset`.
    pub fn pan(&mut self, offset: Vec3) {
        self.target += offset;
    }

    /// Looks at `target`, from `distance` away or as close as the camera can get. If the camera is
    /// closer already, it stays as close.
    pub fn look_closer(&mut self, target: Vec3, distance: f32) {
        self.target = target;
        self.distance = distance.max(MIN_DISTANCE).min(self.distance);
    }

    /// Zooms by multiplying the camera's distance by `factor`, relative to `point`. The camera
    /// and its target move towards `point`, or away from it for a factor above 1, so that a
    /// point under the cursor stays there. The distance stays between [`MIN_DISTANCE`] and
    /// [`MAX_DISTANCE`].
    pub fn zoom_about(&mut self, point: Vec3, factor: f32) {
        let distance = (self.distance * factor).clamp(MIN_DISTANCE, MAX_DISTANCE);
        if self.distance <= 0.0 {
            self.distance = distance;
            return;
        }
        let factor = distance / self.distance;
        self.target = point + (self.target - point) * factor;
        self.distance = distance;
    }

    /// Where `ray` meets the plane that goes through the target and faces the camera, or `None`
    /// if that is not in front of the camera.
    pub fn focal_point(&self, ray: Ray3d) -> Option<Vec3> {
        let normal = self.rotation() * Vec3::Z;
        let plane = InfinitePlane3d::new(normal);
        ray.intersect_plane(self.target, plane)
            .map(|distance| ray.get_point(distance))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        a.abs_diff_eq(b, 1e-4)
    }

    #[test]
    fn looking_from_puts_the_camera_at_the_eye_facing_the_target() {
        let eye = Vec3::new(-10.0, 5.0, 0.0);
        let target = Vec3::new(1.0, 0.0, 2.0);
        let orbit = OrbitCamera::looking_from(eye, target);
        let transform = orbit.transform();
        assert!(close(transform.translation, eye));
        assert!(close(*transform.forward(), (target - eye).normalize()));
        assert!(transform.up().y > 0.0, "upright");
    }

    #[test]
    fn negative_pitch_looks_down_from_above() {
        let orbit = OrbitCamera::looking_from(Vec3::new(0.0, 5.0, 5.0), Vec3::ZERO);
        assert!(orbit.pitch < 0.0);
    }

    #[test]
    fn orbiting_keeps_the_distance_and_target() {
        let mut orbit = OrbitCamera::looking_from(Vec3::new(0.0, 0.0, 4.0), Vec3::ONE);
        orbit.orbit(1.0, -0.5);
        assert!((orbit.eye().distance(Vec3::ONE) - orbit.distance).abs() < 1e-4);
        assert!(close(
            orbit.transform().forward().into(),
            (Vec3::ONE - orbit.eye()).normalize()
        ));
    }

    #[test]
    fn pitch_stops_short_of_straight_down() {
        let mut orbit = OrbitCamera::looking_from(Vec3::Z, Vec3::ZERO);
        orbit.orbit(0.0, -10.0);
        assert_eq!(orbit.pitch, -PITCH_LIMIT);
        orbit.orbit(0.0, 20.0);
        assert_eq!(orbit.pitch, PITCH_LIMIT);
    }

    #[test]
    fn zooming_about_a_point_keeps_it_in_line_with_the_camera() {
        let mut orbit = OrbitCamera::looking_from(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO);
        let point = Vec3::new(2.0, 1.0, 0.0);
        let before = (point - orbit.eye()).normalize();
        orbit.zoom_about(point, 0.5);
        assert_eq!(orbit.distance, 5.0);
        assert!(close((point - orbit.eye()).normalize(), before));
        assert!(close(orbit.target, Vec3::new(1.0, 0.5, 0.0)));
    }

    #[test]
    fn zoom_is_kept_within_its_limits() {
        let mut orbit = OrbitCamera::looking_from(Vec3::new(0.0, 0.0, 10.0), Vec3::ZERO);
        let point = Vec3::new(2.0, 0.0, 0.0);
        orbit.zoom_about(point, 0.0001);
        assert_eq!(orbit.distance, MIN_DISTANCE);
        assert!(close(orbit.target, Vec3::new(1.96, 0.0, 0.0)));
        orbit.zoom_about(point, 1e6);
        assert_eq!(orbit.distance, MAX_DISTANCE);
    }

    #[test]
    fn the_focal_point_is_on_the_plane_through_the_target() {
        let orbit = OrbitCamera::looking_from(Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 1.0));
        let ray = Ray3d::new(orbit.eye(), Dir3::new(Vec3::new(1.0, 0.0, -9.0)).unwrap());
        assert!(close(
            orbit.focal_point(ray).unwrap(),
            Vec3::new(1.0, 0.0, 1.0)
        ));
        let away = Ray3d::new(orbit.eye(), Dir3::Z);
        assert_eq!(orbit.focal_point(away), None);
    }
}

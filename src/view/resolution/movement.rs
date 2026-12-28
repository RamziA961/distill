//! Tells whether the camera is moving.

use std::time::Duration;

use bevy::prelude::*;

/// How long the camera has to be still before it counts as resting. It is long enough that the
/// notches of a mouse wheel are one movement.
const REST: Duration = Duration::from_millis(200);

/// Follows the camera from frame to frame.
#[derive(Default)]
pub(super) struct Movement {
    /// Where the camera was in the last frame.
    last: Transform,
    /// The time since the camera last changed its place, or `None` if it is resting.
    still: Option<Duration>,
    /// Whether the camera moves, and did not only jump once.
    moving: bool,
}

impl Movement {
    /// Whether the camera is moving, now that it is at `camera`. `by_hand` is whether the user
    /// holds a mouse button or turns the wheel, and `passed` is the time since the last frame.
    pub(super) fn goes_on(&mut self, camera: Transform, by_hand: bool, passed: Duration) -> bool {
        if camera != self.last {
            // An agent moves the camera in a single jump, and may take a picture right after.
            self.moving |= by_hand || self.still.is_some();
            self.last = camera;
            self.still = Some(Duration::ZERO);
        } else if by_hand {
            // The user may pause with the button held, and then go on.
            self.still = self.still.and(Some(Duration::ZERO));
        } else {
            self.still = (self.still.map(|still| still + passed)).filter(|still| *still < REST);
        }
        self.moving &= self.still.is_some();
        self.moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the camera is moving after each of `frames` frames of 20 ms, in which its place
    /// changes or not.
    fn frames(movement: &mut Movement, frames: usize, changes: bool, by_hand: bool) -> Vec<bool> {
        let step = if changes { Vec3::X } else { Vec3::ZERO };
        (0..frames)
            .map(|_| {
                let camera = Transform::from_translation(movement.last.translation + step);
                movement.goes_on(camera, by_hand, Duration::from_millis(20))
            })
            .collect()
    }

    #[test]
    fn a_drag_is_a_movement_until_the_camera_rests() {
        let mut movement = Movement::default();
        assert_eq!(frames(&mut movement, 3, true, true), [true; 3]);
        // The user pauses, and then lets go of the button.
        assert_eq!(frames(&mut movement, 50, false, true), [true; 50]);
        assert_eq!(frames(&mut movement, 9, false, false), [true; 9]);
        assert_eq!(frames(&mut movement, 2, false, false), [false; 2]);
        // Holding a button elsewhere does not move the camera.
        assert_eq!(frames(&mut movement, 2, false, true), [false; 2]);
    }

    #[test]
    fn a_single_jump_is_not_a_movement() {
        let mut movement = Movement::default();
        assert_eq!(frames(&mut movement, 1, true, false), [false]);
        assert_eq!(frames(&mut movement, 50, false, false), [false; 50]);
        // A turn to one of the sides takes many frames.
        assert_eq!(frames(&mut movement, 3, true, false), [false, true, true]);
    }
}

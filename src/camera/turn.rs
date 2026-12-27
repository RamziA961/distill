//! Turns the camera when asked. It can swing round to look from a side, or turn by an angle
//! right away, as in a drag.

use bevy::prelude::*;

use super::{MainCamera, orbit::OrbitCamera};

/// How long the camera takes to swing round, in seconds.
const SWING_SECONDS: f32 = 0.3;

/// Asks the app's camera to turn around its target.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    /// Swing round, to look at the target from this direction.
    From(Vec3),
    /// Swing by a yaw and a pitch, in radians, starting from where the last swing ends.
    Step(Vec2),
    /// Turn by a yaw and a pitch, in radians, right away.
    By(Vec2),
}

/// The camera's movement to where it was asked to look from.
pub(super) struct Swing {
    /// The yaw and pitch at the start. The yaw is chosen so that it goes the short way round to
    /// that of `to`.
    from: Vec2,
    /// The yaw and pitch at the end.
    to: Vec2,
    seconds: f32,
    /// The yaw and pitch that the camera was last given.
    last: Vec2,
}

impl Swing {
    fn new(orbit: &OrbitCamera, to: Vec2) -> Self {
        let now = angles(orbit);
        // Go the short way round.
        let turn = (to.x - now.x + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        Self {
            from: Vec2::new(to.x - turn, now.y),
            to,
            seconds: 0.0,
            last: now,
        }
    }

    /// Moves on by `seconds`, and returns the new yaw and pitch. The movement starts and ends
    /// gently.
    fn advance(&mut self, seconds: f32) -> Vec2 {
        self.seconds += seconds;
        let along = (self.seconds / SWING_SECONDS).min(1.0);
        self.from.lerp(self.to, along * along * (3.0 - 2.0 * along))
    }

    fn is_over(&self) -> bool {
        self.seconds >= SWING_SECONDS
    }
}

fn angles(orbit: &OrbitCamera) -> Vec2 {
    Vec2::new(orbit.yaw, orbit.pitch)
}

/// Turns the camera as asked, and continues a swing that is under way. If anything else turns
/// the camera in the meantime, such as a drag, the swing ends.
pub(super) fn turn(
    mut turns: MessageReader<Turn>,
    mut orbit: Single<&mut OrbitCamera, With<MainCamera>>,
    time: Res<Time<Real>>,
    mut swing: Local<Option<Swing>>,
) {
    if (swing.as_ref()).is_some_and(|swing| swing.last != angles(&orbit)) {
        *swing = None;
    }
    for turn in turns.read() {
        match *turn {
            Turn::From(way) => {
                let to = OrbitCamera::looking_from(way, Vec3::ZERO).tilted();
                *swing = Some(Swing::new(&orbit, angles(&to)));
            }
            Turn::Step(by) => {
                let mut to = **orbit;
                if let Some(swing) = &*swing {
                    (to.yaw, to.pitch) = swing.to.into();
                }
                to.orbit(by.x, by.y);
                *swing = Some(Swing::new(&orbit, angles(&to)));
            }
            Turn::By(by) => {
                *swing = None;
                orbit.orbit(by.x, by.y);
            }
        }
    }
    if let Some(on_its_way) = swing.as_mut() {
        (orbit.yaw, orbit.pitch) = on_its_way.advance(time.delta_secs()).into();
        on_its_way.last = angles(&orbit);
        if on_its_way.is_over() {
            // Bring the angles into the same range as after a drag, at most one turn.
            orbit.orbit(0.0, 0.0);
            *swing = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{f32::consts::FRAC_PI_2, time::Duration};

    use super::*;

    /// An app whose camera looks from `way`. `pass` moves its clock forward.
    fn app(way: Vec3) -> App {
        let mut app = App::new();
        app.add_message::<Turn>()
            .init_resource::<Time<Real>>()
            .add_systems(Update, turn);
        let orbit = OrbitCamera::looking_from(way, Vec3::ZERO);
        app.world_mut().spawn((MainCamera, orbit));
        app
    }

    fn pass(app: &mut App, seconds: f32) -> OrbitCamera {
        (app.world_mut().resource_mut::<Time<Real>>()).advance_by(Duration::from_secs_f32(seconds));
        app.update();
        let mut cameras = app.world_mut().query::<&OrbitCamera>();
        *cameras.single(app.world()).unwrap()
    }

    #[test]
    fn the_camera_swings_the_short_way_round_to_a_side() {
        // Go from slightly left of the back to slightly right of it.
        let mut app = app(Vec3::new(-1.0, 0.0, -4.0));
        app.world_mut()
            .write_message(Turn::From(Vec3::new(1.0, 0.0, -4.0)));
        let halfway = pass(&mut app, SWING_SECONDS / 2.0);
        assert!(halfway.eye().z < -4.0, "round the back: {halfway:?}");
        let end = pass(&mut app, SWING_SECONDS);
        let way = end.eye().normalize();
        assert!(way.abs_diff_eq(Vec3::new(1.0, 0.0, -4.0).normalize(), 1e-4));
        assert_eq!(pass(&mut app, 1.0), end, "it stays there");
    }

    #[test]
    fn a_drag_ends_a_swing() {
        let mut app = app(Vec3::Z);
        app.world_mut().write_message(Turn::From(Vec3::X));
        pass(&mut app, SWING_SECONDS / 2.0);
        let mut cameras = app.world_mut().query::<&mut OrbitCamera>();
        cameras.single_mut(app.world_mut()).unwrap().orbit(0.1, 0.0);
        let dragged = pass(&mut app, 0.0);
        assert_eq!(pass(&mut app, 1.0), dragged);
    }

    #[test]
    fn steps_add_up_while_the_camera_swings() {
        let mut app = app(Vec3::Z);
        for _ in 0..2 {
            let step = Vec2::new(FRAC_PI_2 / 2.0, 0.0);
            app.world_mut().write_message(Turn::Step(step));
            pass(&mut app, SWING_SECONDS / 4.0);
        }
        let end = pass(&mut app, 1.0);
        assert!((end.yaw - FRAC_PI_2).abs() < 1e-4, "{end:?}");
    }
}

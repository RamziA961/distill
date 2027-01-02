//! Moves the camera when asked. It can swing round to look from a side, go to something and look at it,
//! or turn by an angle right away, as in a drag.

use bevy::prelude::*;

use super::{MainCamera, orbit::OrbitCamera};

/// How long the camera takes to swing round, in seconds.
const SWING_SECONDS: f32 = 0.3;

/// How long the camera takes to go to something else, in seconds.
const TRAVEL_SECONDS: f32 = 0.7;

/// Asks the app's camera to turn around its target, or to go to another one.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub enum Turn {
    /// Swing round, to look at the target from this direction.
    From(Vec3),
    /// Swing by a yaw and a pitch, in radians, starting from where the last swing ends.
    Step(Vec2),
    /// Turn by a yaw and a pitch, in radians, right away.
    By(Vec2),
    /// Go to `target`, and look at it from `distance` away, or from closer if the camera is closer
    /// already.
    LookAt {
        target: Vec3,
        distance: f32,
        /// The direction to look from, or `None` to look from the same one as now.
        from: Option<Vec3>,
    },
}

/// The camera's movement to where it was asked to be.
pub(super) struct Swing {
    /// The start. Its yaw is chosen so that the camera goes the short way round to that of `to`.
    from: OrbitCamera,
    to: OrbitCamera,
    /// How long it has been going on.
    seconds: f32,
    /// How long it takes in all.
    duration: f32,
    /// Where the camera was last put.
    last: OrbitCamera,
}

impl Swing {
    fn new(now: &OrbitCamera, to: OrbitCamera, duration: f32) -> Self {
        // Go the short way round.
        let turn = (to.yaw - now.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        let yaw = to.yaw - turn;
        Self {
            from: OrbitCamera { yaw, ..*now },
            to,
            seconds: 0.0,
            duration,
            last: *now,
        }
    }

    /// Moves on by `seconds`, and returns where the camera is then. The movement starts and ends
    /// gently.
    fn advance(&mut self, seconds: f32) -> OrbitCamera {
        self.seconds += seconds;
        if self.is_over() {
            return self.to;
        }
        let Self { from, to, .. } = self;
        let along = self.seconds / self.duration;
        let along = along * along * (3.0 - 2.0 * along);
        // What it goes to can be on the other side of the model. Move away in between, so that the
        // camera goes around the model and not through it.
        let away = from.target.distance(to.target) * 4.0 * along * (1.0 - along);
        OrbitCamera {
            target: from.target.lerp(to.target, along),
            distance: from.distance.lerp(to.distance, along) + away,
            yaw: from.yaw.lerp(to.yaw, along),
            pitch: from.pitch.lerp(to.pitch, along),
        }
    }

    /// Lets the user decide, if something else has moved the camera to `now` since it was last put
    /// somewhere. After a drag that turned it, the swing is over, and this returns false. If it was
    /// moved or zoomed, it only goes on turning.
    fn gives_way(&mut self, now: &OrbitCamera) -> bool {
        if (self.last.yaw, self.last.pitch) != (now.yaw, now.pitch) {
            return false;
        }
        if (self.last.target, self.last.distance) != (now.target, now.distance) {
            for end in [&mut self.from, &mut self.to] {
                (end.target, end.distance) = (now.target, now.distance);
            }
        }
        true
    }

    fn is_over(&self) -> bool {
        self.seconds >= self.duration
    }
}

/// `orbit`, turned to look at its target from the direction `way`.
fn seen_from(orbit: OrbitCamera, way: Vec3) -> OrbitCamera {
    let OrbitCamera { yaw, pitch, .. } = OrbitCamera::looking_from(way, Vec3::ZERO).tilted();
    OrbitCamera {
        yaw,
        pitch,
        ..orbit
    }
}

/// Moves the camera as asked, and continues a swing that is under way. If anything else turns
/// the camera in the meantime, such as a drag, the swing ends.
pub(super) fn turn(
    mut turns: MessageReader<Turn>,
    mut orbit: Single<&mut OrbitCamera, With<MainCamera>>,
    time: Res<Time<Real>>,
    mut swing: Local<Option<Swing>>,
) {
    swing.take_if(|swing| !swing.gives_way(&orbit));
    for turn in turns.read() {
        // Start from where the last swing ends, so that several in a row add up.
        let end = swing.as_ref().map_or(**orbit, |swing| swing.to);
        // A swing round does not cut short the way to something else.
        let left = (swing.as_ref()).map_or(0.0, |swing| swing.duration - swing.seconds);
        let (to, seconds) = match *turn {
            Turn::From(way) => (seen_from(end, way), SWING_SECONDS.max(left)),
            Turn::Step(by) => {
                let mut to = end;
                to.orbit(by.x, by.y);
                (to, SWING_SECONDS.max(left))
            }
            Turn::By(by) => {
                *swing = None;
                orbit.orbit(by.x, by.y);
                continue;
            }
            Turn::LookAt {
                target,
                distance,
                from,
            } => {
                let mut to = from.map_or(end, |way| seen_from(end, way));
                to.look_closer(target, distance);
                (to, TRAVEL_SECONDS)
            }
        };
        *swing = Some(Swing::new(&orbit, to, seconds));
    }
    if let Some(on_its_way) = swing.as_mut() {
        **orbit = on_its_way.advance(time.delta_secs());
        on_its_way.last = **orbit;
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

    /// The next problem can be on the other side of the model.
    #[test]
    fn the_camera_goes_to_something_in_one_gentle_movement() {
        let mut app = app(2.0 * Vec3::Z);
        let start = pass(&mut app, 0.0);
        let target = Vec3::new(0.0, 0.0, -1.0);
        app.world_mut().write_message(Turn::LookAt {
            target,
            distance: 0.5,
            from: Some(Vec3::NEG_Z),
        });
        const FRAMES: usize = 60;
        let mut path = vec![start];
        for _ in 0..FRAMES {
            path.push(pass(&mut app, TRAVEL_SECONDS / FRAMES as f32));
        }
        let end = pass(&mut app, TRAVEL_SECONDS);
        assert!(end.eye().abs_diff_eq(Vec3::new(0.0, 0.0, -1.5), 1e-4));
        assert_eq!((end.target, end.distance), (target, 0.5));
        for pair in path.windows(2) {
            let step = pair[0].eye().distance(pair[1].eye());
            assert!(step < 0.25, "a jump of {step}: {pair:?}");
            // The model is a ball that reaches from the one side to the other.
            assert!(pair[1].eye().length() > 1.0, "in the model: {pair:?}");
        }
        let first = path[0].eye().distance(path[1].eye());
        assert!(first < 0.02, "a sudden start: {first}");
    }

    #[test]
    fn zooming_on_the_way_keeps_the_camera_there() {
        let mut app = app(2.0 * Vec3::Z);
        app.world_mut().write_message(Turn::LookAt {
            target: Vec3::X,
            distance: 0.5,
            from: None,
        });
        let halfway = pass(&mut app, TRAVEL_SECONDS / 2.0);
        let mut cameras = app.world_mut().query::<&mut OrbitCamera>();
        (cameras.single_mut(app.world_mut()).unwrap()).zoom_about(halfway.target, 0.5);
        let end = pass(&mut app, TRAVEL_SECONDS);
        assert_eq!(end.target, halfway.target);
        assert_eq!(end.distance, 0.5 * halfway.distance);
    }
}

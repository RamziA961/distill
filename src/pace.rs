//! How often the window is drawn. While something changes, this is as often as the display
//! refreshes. While nothing does, it is only a few times per second, so that an open model does
//! not keep the GPU busy.

use std::time::Duration;

use bevy::{
    platform::time::Instant,
    prelude::*,
    render::view::screenshot::Screenshot,
    window::WindowEvent,
    winit::{UpdateMode, WinitSettings},
};
use distill_bevy::{PipelineStatus, SdfPipeline};

/// How long to keep drawing frames after the last change. Some things only follow a few frames
/// after a change, such as shaders that are still compiling, a copy of the field that is read
/// back for measuring, or the camera of a render that is waiting to be captured.
const LINGER: Duration = Duration::from_millis(500);

/// The time between frames while nothing changes. It is short enough that nobody notices the
/// delay when the app answers the control server, reloads an edited file, or picks up what
/// another thread has finished.
const IDLE_FRAME: Duration = Duration::from_millis(100);

/// The time between frames while something changes but the window does not have the focus.
/// Frames may then not wait for the display.
const UNFOCUSED_FRAME: Duration = Duration::from_nanos(16_666_667);

/// Whether nothing is changing, so that the window is only drawn a few times per second.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Idle(pub bool);

/// Only draws the window as often as its content changes.
pub struct PacePlugin;

impl Plugin for PacePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(settings(true))
            .init_resource::<Idle>()
            .add_systems(Last, pace_frames);
    }
}

/// How often to update the app, depending on whether something is changing. In both cases, it
/// reacts immediately to events such as the mouse moving over the window.
fn settings(active: bool) -> WinitSettings {
    if active {
        WinitSettings {
            focused_mode: UpdateMode::Continuous,
            unfocused_mode: UpdateMode::reactive_low_power(UNFOCUSED_FRAME),
        }
    } else {
        // Do not react when the mouse moves elsewhere on the desktop.
        WinitSettings {
            focused_mode: UpdateMode::reactive_low_power(IDLE_FRAME),
            unfocused_mode: UpdateMode::reactive_low_power(IDLE_FRAME),
        }
    }
}

/// An image that is being captured, or a new camera that will draw one.
type Capturing = Or<(With<Screenshot>, Added<Camera>)>;

fn pace_frames(
    mut events: MessageReader<WindowEvent>,
    models: Query<Option<&PipelineStatus>, With<SdfPipeline>>,
    captures: Query<(), Capturing>,
    mut last_change: Local<Option<Instant>>,
    mut winit: ResMut<WinitSettings>,
    mut idle: ResMut<Idle>,
) {
    let touched = events.read().count() > 0;
    let working = models
        .iter()
        .any(|status| status.is_none_or(|status| !status.is_settled()));
    let now = Instant::now();
    if touched || working || !captures.is_empty() {
        *last_change = Some(now);
    }
    let active = last_change.is_some_and(|last| now.duration_since(last) < LINGER);
    idle.set_if_neq(Idle(!active));
    let wanted = settings(active);
    if winit.focused_mode != wanted.focused_mode || winit.unfocused_mode != wanted.unfocused_mode {
        *winit = wanted;
    }
}

#[cfg(test)]
mod tests {
    use bevy::window::{CursorMoved, WindowEvent};

    use super::*;

    fn is_active(app: &App) -> bool {
        app.world().resource::<WinitSettings>().focused_mode == UpdateMode::Continuous
    }

    /// Frames are drawn at the full rate while a model's steps run, and for a while after the
    /// mouse moves. They slow down once neither has happened for [`LINGER`].
    #[test]
    fn frames_slow_down_once_nothing_changes() {
        let mut app = App::new();
        app.add_message::<WindowEvent>().add_plugins(PacePlugin);
        let model = app
            .world_mut()
            .spawn((
                SdfPipeline::new(Handle::default()),
                PipelineStatus::default(),
            ))
            .id();
        app.update();
        std::thread::sleep(LINGER);
        app.update();
        assert!(is_active(&app), "its steps have not settled");

        app.world_mut().despawn(model);
        app.update();
        std::thread::sleep(LINGER);
        app.update();
        assert!(!is_active(&app), "nothing changes");

        let moved = CursorMoved {
            window: Entity::PLACEHOLDER,
            position: Vec2::ZERO,
            delta: None,
        };
        app.world_mut().write_message(WindowEvent::from(moved));
        app.update();
        assert!(is_active(&app), "the mouse moved");
    }
}

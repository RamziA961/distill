use bevy::{
    input::mouse::{AccumulatedMouseScroll, MouseScrollUnit},
    prelude::*,
    window::PrimaryWindow,
};
use bevy_egui::input::EguiWantsInput;

use crate::camera::{configuration::CameraConfiguration, marker::CameraMarker, orbit::OrbitCamera};

/// How many pixels of a touchpad's scroll count as one line of a wheel.
const PIXELS_PER_LINE: f32 = 40.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    Orbit,
    Pan,
}

/// A drag that started over the 3D view. It goes on until its button is let go, even over
/// an editor window.
#[derive(Clone, Copy, Debug)]
pub struct Drag {
    mode: DragMode,
    button: MouseButton,
    /// Where the cursor was last frame, in logical pixels.
    last: Vec2,
}

/// Set while something in the 3D view, such as the section's handle, has the pointer: the
/// camera then starts no drag.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct ViewPointerTaken(pub bool);

/// Whether the pointer is over `camera`'s viewport, away from any editor window or widget.
pub fn pointer_over_view(window: &Window, camera: &Camera, egui: &EguiWantsInput) -> bool {
    !egui.wants_any_pointer_input()
        && window.cursor_position().is_some_and(|cursor| {
            camera
                .logical_viewport_rect()
                .is_some_and(|rect| rect.contains(cursor))
        })
}

/// Orbits, pans and zooms the camera with the mouse. Drags and the wheel start only over
/// the camera's viewport and away from any editor window or widget.
#[allow(clippy::too_many_arguments)]
pub fn orbit_camera_system<C>(
    camera: Single<(&mut OrbitCamera, &mut Transform, &Camera), With<C>>,
    window: Single<&Window, With<PrimaryWindow>>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    scroll: Res<AccumulatedMouseScroll>,
    egui: Res<EguiWantsInput>,
    taken: Res<ViewPointerTaken>,
    config: Res<CameraConfiguration<C>>,
    mut drag: Local<Option<Drag>>,
) where
    C: CameraMarker + Component + Clone,
{
    let (mut orbit, mut transform, camera) = camera.into_inner();
    let cursor = window.cursor_position();
    let over_view = pointer_over_view(&window, camera, &egui);

    if drag.is_some_and(|drag| !buttons.pressed(drag.button)) {
        *drag = None;
    }
    if drag.is_none()
        && over_view
        && !taken.0
        && let Some(cursor) = cursor
    {
        let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        *drag = [MouseButton::Left, MouseButton::Right, MouseButton::Middle]
            .into_iter()
            .find(|button| buttons.just_pressed(*button))
            .map(|button| Drag {
                mode: if button == MouseButton::Left && !shift {
                    DragMode::Orbit
                } else {
                    DragMode::Pan
                },
                button,
                last: cursor,
            });
    }

    // A ray through `position` on the window, from the camera where the orbit puts it.
    let ray = |orbit: &OrbitCamera, position: Vec2| {
        camera
            .viewport_to_world(&GlobalTransform::from(orbit.transform()), position)
            .ok()
    };

    if let Some(drag) = drag.as_mut()
        && let Some(cursor) = cursor
        && cursor != drag.last
    {
        let delta = cursor - drag.last;
        match drag.mode {
            DragMode::Orbit => orbit.orbit(
                -delta.x * config.orbit_sensitivity,
                -delta.y * config.orbit_sensitivity,
                config.pitch_limit,
            ),
            // The point grabbed on the target's plane follows the cursor.
            DragMode::Pan => {
                let grabbed = ray(&orbit, drag.last).and_then(|ray| orbit.focal_point(ray));
                let now = ray(&orbit, cursor).and_then(|ray| orbit.focal_point(ray));
                if let (Some(grabbed), Some(now)) = (grabbed, now) {
                    orbit.pan(grabbed - now);
                }
            }
        }
        drag.last = cursor;
    }

    let lines = match scroll.unit {
        MouseScrollUnit::Line => scroll.delta.y,
        MouseScrollUnit::Pixel => scroll.delta.y / PIXELS_PER_LINE,
    };
    if lines != 0.0
        && over_view
        && let Some(cursor) = cursor
    {
        let point = ray(&orbit, cursor)
            .and_then(|ray| orbit.focal_point(ray))
            .unwrap_or(orbit.target);
        let factor = config.zoom_per_line.powf(-lines);
        let (min, max) = (config.min_distance, config.max_distance);
        orbit.zoom_about(point, factor, min, max);
    }

    transform.set_if_neq(orbit.transform());
}

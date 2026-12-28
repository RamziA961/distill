//! Moves the camera with the mouse.

use bevy::{
    input::mouse::{AccumulatedMouseScroll, MouseScrollUnit},
    prelude::*,
    window::PrimaryWindow,
};
use bevy_egui::input::EguiWantsInput;

use super::{
    MainCamera,
    orbit::OrbitCamera,
    pointer::{ViewPointerTaken, pointer_over_view},
};

/// How far a drag turns the camera, in radians per logical pixel.
const ORBIT_SENSITIVITY: f32 = 0.006;

/// The factor by which one line of the wheel changes the distance to the target.
const ZOOM_PER_LINE: f32 = 1.15;

/// How many pixels of scrolling on a touchpad count as one line of a wheel.
const PIXELS_PER_LINE: f32 = 40.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    Orbit,
    Pan,
}

/// A drag that started over the 3D view. It continues until its button is released, even over an
/// editor window.
#[derive(Clone, Copy, Debug)]
pub struct Drag {
    mode: DragMode,
    button: MouseButton,
    /// Where the cursor was last frame, in logical pixels.
    last: Vec2,
}

impl Drag {
    /// The drag that starts if a button was just pressed with the cursor at `cursor`, or `None`
    /// if none was.
    fn start(
        buttons: &ButtonInput<MouseButton>,
        keys: &ButtonInput<KeyCode>,
        cursor: Vec2,
    ) -> Option<Self> {
        let button = [MouseButton::Left, MouseButton::Right, MouseButton::Middle]
            .into_iter()
            .find(|button| buttons.just_pressed(*button))?;
        let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
        Some(Self {
            mode: if button == MouseButton::Left && !shift {
                DragMode::Orbit
            } else {
                DragMode::Pan
            },
            button,
            last: cursor,
        })
    }
}

/// Orbits, pans and zooms the camera with the mouse. Drags and the wheel start only over
/// the camera's viewport and away from any editor window or widget.
#[allow(clippy::too_many_arguments)]
pub(super) fn orbit_with_mouse(
    camera: Single<(&mut OrbitCamera, &mut Transform, &Camera), With<MainCamera>>,
    window: Single<&Window, With<PrimaryWindow>>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    scroll: Res<AccumulatedMouseScroll>,
    egui: Res<EguiWantsInput>,
    taken: Res<ViewPointerTaken>,
    mut drag: Local<Option<Drag>>,
) {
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
        *drag = Drag::start(&buttons, &keys, cursor);
    }

    // The point on the plane through the target that is under `position` on the window.
    let under = |orbit: &OrbitCamera, position: Vec2| {
        let transform = GlobalTransform::from(orbit.transform());
        let ray = camera.viewport_to_world(&transform, position).ok()?;
        orbit.focal_point(ray)
    };

    if let Some(drag) = drag.as_mut()
        && let Some(cursor) = cursor
        && cursor != drag.last
    {
        let delta = cursor - drag.last;
        match drag.mode {
            DragMode::Orbit => {
                orbit.orbit(-delta.x * ORBIT_SENSITIVITY, -delta.y * ORBIT_SENSITIVITY)
            }
            // The point that was grabbed on the target's plane follows the cursor.
            DragMode::Pan => {
                if let (Some(grabbed), Some(now)) =
                    (under(&orbit, drag.last), under(&orbit, cursor))
                {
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
        let point = under(&orbit, cursor).unwrap_or(orbit.target);
        orbit.zoom_about(point, ZOOM_PER_LINE.powf(-lines));
    }

    transform.set_if_neq(orbit.transform());
}

//! The pointer over the 3D view: where it is, what it points at, and whether it is over the view
//! and not over an editor window. It also tells a click from a drag.

use bevy::{ecs::system::SystemParam, prelude::*, window::PrimaryWindow};
use bevy_egui::input::EguiWantsInput;

use super::MainCamera;

/// Set while something in the 3D view, such as the section's handle, is using the pointer. The
/// camera then does not start a drag.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct ViewPointerTaken(pub bool);

/// Whether the pointer is over `camera`'s viewport, and not over any editor window or widget.
pub fn pointer_over_view(window: &Window, camera: &Camera, egui: &EguiWantsInput) -> bool {
    !egui.wants_any_pointer_input()
        && window.cursor_position().is_some_and(|cursor| {
            camera
                .logical_viewport_rect()
                .is_some_and(|rect| rect.contains(cursor))
        })
}

/// How far the cursor may move between pressing and releasing the button for this to be a click
/// and not a drag, in logical pixels.
const CLICK_PIXELS: f32 = 4.0;

/// A press of the left button. It becomes a click if the button is released near where it was
/// pressed.
#[derive(Debug, Default)]
pub struct Click(Option<Vec2>);

impl Click {
    /// Starts a press with the cursor at `cursor`.
    pub fn press(&mut self, cursor: Option<Vec2>) {
        self.0 = cursor;
    }

    /// Whether the button was released in this frame and the press was a click.
    pub fn clicked(&mut self, buttons: &ButtonInput<MouseButton>, cursor: Option<Vec2>) -> bool {
        let clicked = buttons.just_released(MouseButton::Left)
            && self
                .0
                .zip(cursor)
                .is_some_and(|(pressed, cursor)| pressed.distance(cursor) <= CLICK_PIXELS);
        if !buttons.pressed(MouseButton::Left) {
            self.0 = None;
        }
        clicked
    }
}

/// The pointer, relative to the view of the app's camera.
#[derive(SystemParam)]
pub struct ViewPointer<'w, 's> {
    camera: Single<'w, 's, (&'static Camera, &'static GlobalTransform), With<MainCamera>>,
    window: Single<'w, 's, &'static Window, With<PrimaryWindow>>,
    egui: Res<'w, EguiWantsInput>,
}

impl ViewPointer<'_, '_> {
    /// The camera that draws the 3D view.
    pub fn view(&self) -> CameraView<'_> {
        let (camera, transform) = *self.camera;
        CameraView { camera, transform }
    }

    /// Where the cursor is in the window, in logical pixels.
    pub fn cursor(&self) -> Option<Vec2> {
        self.window.cursor_position()
    }

    /// Whether the cursor is over the view, and not over any of the editor's windows.
    pub fn is_over_view(&self) -> bool {
        pointer_over_view(&self.window, self.camera.0, &self.egui)
    }
}

/// The origin and the direction of `ray`, which is in the world, in the space of something with this
/// `placement`. The direction can have any length.
pub fn ray_within(ray: Ray3d, placement: &GlobalTransform) -> (Vec3, Vec3) {
    let from_world = placement.affine().inverse();
    (
        from_world.transform_point3(ray.origin),
        from_world.transform_vector3(*ray.direction),
    )
}

/// How a camera maps the world onto the window.
#[derive(Clone, Copy)]
pub struct CameraView<'a> {
    camera: &'a Camera,
    transform: &'a GlobalTransform,
}

impl CameraView<'_> {
    /// The camera's position in the world.
    pub fn position(&self) -> Vec3 {
        self.transform.translation()
    }

    /// The position in the window of `point`, which is in the world.
    pub fn on_screen(&self, point: Vec3) -> Option<Vec2> {
        self.camera.world_to_viewport(self.transform, point).ok()
    }

    /// The ray from the camera through `cursor`, in the world.
    pub fn ray(&self, cursor: Vec2) -> Option<Ray3d> {
        self.camera.viewport_to_world(self.transform, cursor).ok()
    }

    /// How many pixels a world unit covers at a distance of one unit from the camera.
    pub fn pixels_per_unit(&self) -> f32 {
        let ahead = self.position() + self.transform.forward() * 1.0;
        self.on_screen(ahead)
            .zip(self.on_screen(ahead + self.transform.right() * 1.0))
            .map_or(1.0, |(a, b)| a.distance(b).max(1e-3))
    }
}

//! The pointer over the 3D view: where it is, whether the view has it rather than an editor
//! window, and what it points at.

use bevy::{ecs::system::SystemParam, prelude::*, window::PrimaryWindow};
use bevy_egui::input::EguiWantsInput;

use super::marker::CameraMarkerPrimary;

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

/// The pointer over the app's camera's view.
#[derive(SystemParam)]
pub struct ViewPointer<'w, 's> {
    camera: Single<'w, 's, (&'static Camera, &'static GlobalTransform), With<CameraMarkerPrimary>>,
    window: Single<'w, 's, &'static Window, With<PrimaryWindow>>,
    egui: Res<'w, EguiWantsInput>,
}

impl ViewPointer<'_, '_> {
    pub fn view(&self) -> CameraView<'_> {
        let (camera, transform) = *self.camera;
        CameraView { camera, transform }
    }

    /// Where the cursor is in the window, in logical pixels.
    pub fn cursor(&self) -> Option<Vec2> {
        self.window.cursor_position()
    }

    /// Whether the cursor is over the view, away from the editor's windows.
    pub fn is_over_view(&self) -> bool {
        pointer_over_view(&self.window, self.camera.0, &self.egui)
    }
}

/// How a camera maps the world to the window.
#[derive(Clone, Copy)]
pub struct CameraView<'a> {
    camera: &'a Camera,
    transform: &'a GlobalTransform,
}

impl CameraView<'_> {
    /// Where the camera is in the world.
    pub fn position(&self) -> Vec3 {
        self.transform.translation()
    }

    /// Where `point`, in the world, is in the window.
    pub fn on_screen(&self, point: Vec3) -> Option<Vec2> {
        self.camera.world_to_viewport(self.transform, point).ok()
    }

    /// The ray from the camera through `cursor`, in the world.
    pub fn ray(&self, cursor: Vec2) -> Option<Ray3d> {
        self.camera.viewport_to_world(self.transform, cursor).ok()
    }

    /// The pixels a world unit covers one unit in front of the camera.
    pub fn pixels_per_unit(&self) -> f32 {
        let ahead = self.position() + self.transform.forward() * 1.0;
        self.on_screen(ahead)
            .zip(self.on_screen(ahead + self.transform.right() * 1.0))
            .map_or(1.0, |(a, b)| a.distance(b).max(1e-3))
    }
}

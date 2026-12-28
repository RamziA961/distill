//! The 3D view's camera, which orbits the model with the mouse:
//!
//! - Dragging with the left button turns the camera around its target.
//! - Dragging with the right or middle button, or with Shift and the left button, pans it.
//! - The wheel zooms towards the point under the cursor.
//!
//! The camera only uses the mouse over the 3D view, where no editor window is. The keymap's view
//! actions frame everything that is shown, and turn the camera to the front, side and top. The
//! editor's view cube can turn it to any side.

use bevy::prelude::*;

use pointer::ViewPointerTaken;

mod controls;
pub(crate) mod orbit;
pub(crate) mod pointer;
pub(crate) mod turn;
pub(crate) mod views;

/// The camera that draws the 3D view, and that the mouse orbits.
#[derive(Component, Clone, Default)]
pub struct MainCamera;

/// The systems that move the camera. Anything that takes the pointer away from them must run
/// before.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CameraControls;

/// Moves the [`MainCamera`] with the mouse and the keymap's view actions.
pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ViewPointerTaken>()
            .add_message::<turn::Turn>()
            .add_systems(
                Update,
                (views::turn_or_frame, turn::turn, controls::orbit_with_mouse)
                    .chain()
                    .in_set(CameraControls),
            );
    }
}

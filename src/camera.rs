//! The 3D view's camera, which orbits the model with the mouse: left-drag turns it around
//! its target, right- or middle-drag (or Shift and left-drag) pans, and the wheel zooms
//! towards the point under the cursor. It takes the mouse only over the 3D view, where no
//! editor window is. The keymap's view actions frame everything shown and turn the camera
//! to the front, side and top, and the editor's view cube to any side.

use bevy::prelude::*;

use pointer::ViewPointerTaken;

mod controls;
pub(crate) mod orbit;
pub(crate) mod pointer;
pub(crate) mod turn;
pub(crate) mod views;

/// The camera the 3D view is drawn through, which the mouse orbits.
#[derive(Component, Clone, Default)]
pub struct MainCamera;

/// The systems that move the camera. What takes the pointer from them runs before.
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

//! The 3D view's camera, which orbits the model with the mouse: left-drag turns it around
//! its target, right- or middle-drag (or Shift and left-drag) pans, and the wheel zooms
//! towards the point under the cursor. It takes the mouse only over the 3D view, where no
//! editor window is. The keymap's view actions frame everything shown and turn the camera
//! to the front, side and top.

pub(crate) mod configuration;
pub(crate) mod marker;
pub(crate) mod orbit;
pub(crate) mod plugin;
pub(crate) mod pointer;
pub(crate) mod systems;

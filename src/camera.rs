//! The 3D view's camera, which orbits the model with the mouse: left-drag turns it around
//! its target, right- or middle-drag (or Shift and left-drag) pans, and the wheel zooms
//! towards the point under the cursor. It takes the mouse only over the 3D view, where no
//! editor window is.

pub(crate) mod configuration;
pub(crate) mod marker;
pub(crate) mod orbit;
pub(crate) mod plugin;
pub(crate) mod systems;

//! What the 3D view shows around the model: a floor below it and a background behind it. Renders
//! for an agent have neither, because they only draw their subject.

use bevy::prelude::*;

mod background;
mod floor;

pub use floor::{FloorSpacing, ShowFloor};

/// Draws the floor and the background.
pub struct ScenePlugin;

impl Plugin for ScenePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((background::plugin, floor::plugin));
    }
}

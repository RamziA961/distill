//! User scripts on SDFs: `.distill.wesl` assets compiled as they change, and the step that
//! runs an entity's script on its voxelized mesh to give its [`crate::SdfData`].

use bevy::prelude::*;

mod assets;
mod steps;

pub use assets::{CompiledScript, SCRIPT_EXTENSION, ScriptSource, Scripts};
pub use steps::ScriptStatus;

/// Gives every voxelized mesh its [`crate::SdfData`]: the result of its [`SdfScript`], or
/// the voxelized mesh itself without one. Loads scripts from `.distill.wesl` files and runs
/// them again whenever they change.
pub struct ScriptPlugin;

impl Plugin for ScriptPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<ScriptSource>()
            .register_asset_loader(assets::ScriptLoader)
            .init_resource::<Scripts>()
            .add_plugins(steps::ScriptStepsPlugin);
    }
}

/// Runs a script on an entity's SDF. The entity also needs a
/// [`crate::VoxelizeTargetMarker`]. Without this component the SDF is the voxelized mesh.
#[derive(Component, Clone, Debug)]
pub struct SdfScript {
    pub script: Handle<ScriptSource>,
    /// Values for the script's parameters, by name. Parameters left out take their defaults.
    pub values: Vec<(String, f64)>,
}

impl SdfScript {
    pub fn new(script: Handle<ScriptSource>) -> Self {
        Self {
            script,
            values: Vec::new(),
        }
    }
}

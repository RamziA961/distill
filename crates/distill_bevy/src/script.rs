//! User scripts: `.distill.wesl` assets that are compiled whenever their text changes. If a new
//! version does not compile, the last one that did is kept. Pipelines run them: see
//! [`crate::pipeline::PipelinePlugin`].

use bevy::prelude::*;

mod assets;

pub use assets::{CompiledScript, SCRIPT_EXTENSION, ScriptModules, ScriptSource, Scripts};

/// Loads scripts from `.distill.wesl` files, and compiles them whenever they change.
pub struct ScriptPlugin;

/// Compiles scripts. This runs in `Update`. Systems that read [`Scripts`] should run after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScriptSystems;

impl Plugin for ScriptPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<ScriptSource>()
            .init_asset::<ScriptModules>()
            .register_asset_loader(assets::ScriptLoader)
            .init_resource::<Scripts>()
            .add_systems(Update, assets::compile_scripts.in_set(ScriptSystems));
    }
}

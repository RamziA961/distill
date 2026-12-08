//! User scripts: `.distill.wesl` assets compiled whenever their text changes, keeping the
//! last version that compiled. Pipelines run them; see [`crate::PipelinePlugin`].

use bevy::prelude::*;

mod assets;

pub use assets::{CompiledScript, SCRIPT_EXTENSION, ScriptSource, Scripts};

/// Loads scripts from `.distill.wesl` files and compiles them as they change.
pub struct ScriptPlugin;

/// Compiles scripts. Runs in `Update`; systems that read [`Scripts`] go after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScriptSystems;

impl Plugin for ScriptPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<ScriptSource>()
            .register_asset_loader(assets::ScriptLoader)
            .init_resource::<Scripts>()
            .add_systems(Update, assets::compile_scripts.in_set(ScriptSystems));
    }
}

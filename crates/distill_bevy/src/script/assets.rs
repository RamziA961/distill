//! Scripts as Bevy assets: `.distill.wesl` files that are loaded as text and compiled whenever
//! the text changes. If a new version does not compile, the last one that did is kept.

use std::sync::Arc;

use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    platform::collections::HashMap,
    prelude::*,
};
use distill_gpu::{Script, ScriptError};

/// The file extension of scripts. Bevy's shader loader already uses plain `.wesl`. Bevy picks
/// the loader with the longest matching extension, so scripts need a longer one.
pub const SCRIPT_EXTENSION: &str = "distill.wesl";

/// The source text of a script. Loading only reads the text, so a script that does not compile
/// still loads. Its last version that did compile keeps running, and the error can be shown.
#[derive(Asset, TypePath, Clone, Debug)]
pub struct ScriptSource {
    /// The script's text.
    pub text: String,
}

impl ScriptSource {
    /// A script with this text.
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }
}

/// What came of compiling a script. While the user is typing, a script often does not compile. The
/// last version that did then keeps running, and [`Self::error`] says what is wrong with the
/// latest.
#[derive(Debug, Default)]
pub struct CompiledScript {
    /// The last version that compiled.
    script: Option<Arc<Script>>,
    /// Counts the versions that compiled. A version is not counted if it differs from the one
    /// before only in numbers that are loaded as the script runs.
    revision: u64,
    /// Why the latest version did not compile, if that is the case.
    error: Option<ScriptError>,
    /// The text that was last compiled. It is compared, so that an event that does not change
    /// the text does not run the steps again.
    text: String,
}

impl CompiledScript {
    /// The last version that compiled. This is the one that runs.
    pub fn script(&self) -> Option<&Script> {
        self.script.as_deref()
    }

    /// Why the latest version did not compile, if that is the case. The last version that did
    /// compile keeps running.
    pub fn error(&self) -> Option<&ScriptError> {
        self.error.as_ref()
    }

    /// The text that was last given to the compiler, whether or not it compiled.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn latest(&self) -> Option<(u64, &Arc<Script>)> {
        self.script.as_ref().map(|script| (self.revision, script))
    }
}

/// Every script that is loaded, with what came of compiling it. The app reads this to show errors
/// beside the script.
#[derive(Resource, Debug, Default)]
pub struct Scripts(HashMap<AssetId<ScriptSource>, CompiledScript>);

impl Scripts {
    /// What came of compiling the script `id`. This is `None` until it has been tried.
    pub fn get(&self, id: impl Into<AssetId<ScriptSource>>) -> Option<&CompiledScript> {
        self.0.get(&id.into())
    }
}

#[derive(TypePath, Default)]
pub(super) struct ScriptLoader;

#[derive(Debug, thiserror::Error)]
pub(super) enum ScriptLoadError {
    #[error("cannot read the script: {0}")]
    Io(#[from] std::io::Error),
    #[error("the script is not UTF-8: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
}

impl AssetLoader for ScriptLoader {
    type Asset = ScriptSource;
    type Settings = ();
    type Error = ScriptLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<ScriptSource, ScriptLoadError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(ScriptSource::new(String::from_utf8(bytes)?))
    }

    fn extensions(&self) -> &[&str] {
        &[SCRIPT_EXTENSION]
    }
}

/// Compiles each script when it loads or changes, whether that happens in its file or in memory.
pub(super) fn compile_scripts(
    mut events: MessageReader<AssetEvent<ScriptSource>>,
    sources: Res<Assets<ScriptSource>>,
    mut scripts: ResMut<Scripts>,
    asset_server: Res<AssetServer>,
) {
    for event in events.read() {
        match *event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => {
                let Some(source) = sources.get(id) else {
                    continue;
                };
                let name = asset_server
                    .get_path(id)
                    .map_or_else(|| format!("{id}"), |path| path.to_string());
                if scripts.0.get(&id).is_some_and(|c| c.text == source.text) {
                    continue;
                }
                let compiled = scripts.0.entry(id).or_default();
                compiled.text.clone_from(&source.text);
                let same = compiled.script.as_ref();
                if let Some(script) = same.and_then(|last| last.with_numbers_of(&source.text)) {
                    compiled.script = Some(Arc::new(script));
                    compiled.error = None;
                    continue;
                }
                match Script::compile(&source.text) {
                    Ok(script) => {
                        info!("Compiled script {name}.");
                        compiled.script = Some(Arc::new(script));
                        compiled.revision += 1;
                        compiled.error = None;
                    }
                    Err(error) => {
                        let kept = if compiled.script.is_some() {
                            "; the last version that compiled keeps running"
                        } else {
                            ""
                        };
                        error!("Script {name} does not compile{kept}:\n{error}");
                        compiled.error = Some(error);
                    }
                }
            }
            AssetEvent::Removed { id } => {
                scripts.0.remove(&id);
            }
            AssetEvent::Unused { .. } | AssetEvent::LoadedWithDependencies { .. } => {}
        }
    }
}

//! Scripts as Bevy assets: `.distill.wesl` files that are loaded as text and compiled whenever
//! the text changes. If a new version does not compile, the last one that did is kept.
//!
//! Scripts can share modules, which are an asset too. When one changes, the scripts that may import
//! from it are compiled again.

use std::{collections::BTreeMap, sync::Arc};

use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use distill_script::{Modules, Parameter, Script, ScriptError};

/// The file extension of scripts. Bevy's shader loader already uses plain `.wesl`. Bevy picks
/// the loader with the longest matching extension, so scripts need a longer one.
pub const SCRIPT_EXTENSION: &str = "distill.wesl";

/// The source text of a script. Loading only reads the text, so a script that does not compile
/// still loads, and the error can be shown.
#[derive(Asset, TypePath, Clone, Debug)]
pub struct ScriptSource {
    /// The script's text.
    pub text: String,
    /// The modules that it can import from, if it has any.
    pub modules: Option<Handle<ScriptModules>>,
}

impl ScriptSource {
    /// A script with this text.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            modules: None,
        }
    }

    /// The same script, which can import from `modules`.
    pub fn with_modules(self, modules: Handle<ScriptModules>) -> Self {
        Self {
            modules: Some(modules),
            ..self
        }
    }

    fn modules_id(&self) -> Option<AssetId<ScriptModules>> {
        self.modules.as_ref().map(Handle::id)
    }
}

/// The texts of modules by name: parameters and functions that several scripts share. A script
/// imports from the module `wheel` with `import object::wheel::radius;`.
#[derive(Asset, TypePath, Clone, Debug, Default, PartialEq)]
pub struct ScriptModules(pub BTreeMap<String, String>);

/// What came of compiling a script. While the user is typing, a script often does not compile.
/// [`Self::error`] then says why, and the last version that did compile is kept.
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
    /// The last version that compiled. It only runs if it is also the latest.
    pub fn script(&self) -> Option<&Script> {
        self.script.as_deref()
    }

    /// Why the latest version did not compile, if that is the case. Pipelines with this script then
    /// stay as they were: see [`crate::PipelineStatus`].
    pub fn error(&self) -> Option<&ScriptError> {
        self.error.as_ref()
    }

    pub(crate) fn latest(&self) -> Option<(u64, &Arc<Script>)> {
        self.script.as_ref().map(|script| (self.revision, script))
    }
}

/// Every script and module that is loaded, with what came of compiling it. The app reads this to show
/// errors beside the script.
#[derive(Resource, Debug, Default)]
pub struct Scripts {
    scripts: HashMap<AssetId<ScriptSource>, CompiledScript>,
    modules: HashMap<AssetId<ScriptModules>, Modules>,
    /// The parameters of each module when it last compiled, by the module's name.
    known: HashMap<AssetId<ScriptModules>, BTreeMap<String, Vec<Parameter>>>,
}

impl Scripts {
    /// What came of compiling the script `id`. This is `None` until it has been tried.
    pub fn get(&self, id: impl Into<AssetId<ScriptSource>>) -> Option<&CompiledScript> {
        self.scripts.get(&id.into())
    }

    /// What came of compiling the modules `id`. This is `None` until it has been tried.
    pub fn modules(&self, id: impl Into<AssetId<ScriptModules>>) -> Option<&Modules> {
        self.modules.get(&id.into())
    }

    /// The parameters that the module `name` of the modules `id` declares, according to `text`, its
    /// current text, even if it does not compile at the moment.
    pub fn module_parameters(
        &self,
        id: impl Into<AssetId<ScriptModules>>,
        name: &str,
        text: &str,
    ) -> Vec<Parameter> {
        let known = self.known.get(&id.into()).and_then(|known| known.get(name));
        distill_script::read_parameters(text, known.map_or(&[], Vec::as_slice))
    }

    /// Whether the script `id`, which is now `source`, was compiled as it is now.
    pub(crate) fn is_current(&self, id: AssetId<ScriptSource>, source: &ScriptSource) -> bool {
        let compiled = self.scripts.get(&id);
        compiled.is_some_and(|compiled| compiled.text == source.text)
    }

    /// Whether the modules `id`, which are now `texts`, were compiled as they are now.
    pub(crate) fn are_current(&self, id: AssetId<ScriptModules>, texts: &ScriptModules) -> bool {
        let compiled = self.modules.get(&id);
        compiled.is_some_and(|compiled| compiled.are_of(&texts.0))
    }

    /// Compiles `texts`, the modules `id`, unless this was done already. Returns whether it was not.
    fn compile_modules(&mut self, id: AssetId<ScriptModules>, texts: &ScriptModules) -> bool {
        if self.are_current(id, texts) {
            return false;
        }
        let modules = Modules::compile(&texts.0);
        let known = self.known.entry(id).or_default();
        known.retain(|name, _| texts.0.contains_key(name));
        for name in texts.0.keys() {
            if let Some(parameters) = modules.parameters(name) {
                known.insert(name.clone(), parameters.to_vec());
            }
            if let Some(error) = modules.error(name) {
                error!("Module {name} does not compile:\n{error}");
            }
        }
        self.modules.insert(id, modules);
        true
    }

    /// Compiles `source`, the script `id`, which is called `name` in the log.
    fn compile_script(&mut self, id: AssetId<ScriptSource>, source: &ScriptSource, name: &str) {
        let none = Modules::default();
        let modules = source.modules_id().and_then(|id| self.modules.get(&id));
        let modules = modules.unwrap_or(&none);
        let compiled = self.scripts.entry(id).or_default();
        compiled.text.clone_from(&source.text);
        let last = compiled.script.as_ref();
        if let Some(script) = last.and_then(|last| last.with_numbers_of(&source.text, modules)) {
            compiled.script = Some(Arc::new(script));
            compiled.error = None;
            return;
        }
        match Script::compile_with(&source.text, modules) {
            Ok(script) => {
                info!("Compiled script {name}.");
                compiled.script = Some(Arc::new(script));
                compiled.revision += 1;
                compiled.error = None;
            }
            Err(error) => {
                error!("Script {name} does not compile:\n{error}");
                compiled.error = Some(error);
            }
        }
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

/// Compiles each script when it loads or changes, whether that happens in its file or in memory, and
/// when the modules that it can import from change.
pub(super) fn compile_scripts(
    mut events: MessageReader<AssetEvent<ScriptSource>>,
    mut module_events: MessageReader<AssetEvent<ScriptModules>>,
    sources: Res<Assets<ScriptSource>>,
    modules: Res<Assets<ScriptModules>>,
    mut scripts: ResMut<Scripts>,
    asset_server: Res<AssetServer>,
) {
    // The modules come first, because the scripts need them.
    let mut changed_modules = HashSet::new();
    for event in module_events.read() {
        match *event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => {
                if let Some(texts) = modules.get(id)
                    && scripts.compile_modules(id, texts)
                {
                    changed_modules.insert(id);
                }
            }
            AssetEvent::Removed { id } => {
                scripts.modules.remove(&id);
                scripts.known.remove(&id);
            }
            AssetEvent::Unused { .. } | AssetEvent::LoadedWithDependencies { .. } => {}
        }
    }
    let mut to_compile = HashSet::new();
    for event in events.read() {
        match *event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => {
                let compiled = scripts.scripts.get(&id);
                if let Some(source) = sources.get(id)
                    && compiled.is_none_or(|compiled| compiled.text != source.text)
                {
                    to_compile.insert(id);
                }
            }
            AssetEvent::Removed { id } => {
                scripts.scripts.remove(&id);
            }
            AssetEvent::Unused { .. } | AssetEvent::LoadedWithDependencies { .. } => {}
        }
    }
    if !changed_modules.is_empty() {
        let with_modules = sources.iter().filter(|(_, source)| {
            let modules = source.modules_id();
            modules.is_some_and(|id| changed_modules.contains(&id))
        });
        to_compile.extend(with_modules.map(|(id, _)| id));
    }
    for id in to_compile {
        if let Some(source) = sources.get(id) {
            let path = asset_server.get_path(id);
            let name = path.map_or_else(|| format!("{id}"), |path| path.to_string());
            scripts.compile_script(id, source, &name);
        }
    }
}

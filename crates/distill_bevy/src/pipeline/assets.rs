//! Pipelines as Bevy assets: `.pipeline.ron` files listing steps: scripts with
//! their values, and built-in ones. Loading a pipeline loads its scripts too.

use std::collections::BTreeMap;

use bevy::{
    asset::{AssetLoader, LoadContext, io::Reader},
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::ScriptSource;

/// The extension of pipeline files.
pub const PIPELINE_EXTENSION: &str = "pipeline.ron";

/// Steps run one after another on an SDF, each reading what the one before wrote.
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct Pipeline {
    pub steps: Vec<PipelineStep>,
}

/// One step of a [`Pipeline`].
#[derive(Clone, Debug)]
pub struct PipelineStep {
    /// What the step is called, if it is named; otherwise it goes by its script's file, or
    /// its operation. Changing it does not rerun the pipeline.
    pub name: Option<String>,
    /// A step switched off passes its input through.
    pub enabled: bool,
    pub kind: StepKind,
}

/// What a step runs.
#[derive(Clone, Debug)]
pub enum StepKind {
    Script(StepScript),
    BuiltIn(Operation),
}

/// What a built-in step does: work no script can, as a script runs at each point on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Operation {
    /// Measures the distances again from the surface as the steps before left it, which
    /// stays where it is: see [`distill_gpu::TrueDistances`].
    TrueDistances,
}

impl Operation {
    /// What a step doing it is called, unless it is named.
    pub fn name(self) -> &'static str {
        match self {
            Self::TrueDistances => "true distances",
        }
    }
}

/// What a step goes by wherever steps are listed: the `name` it was given, unless that is
/// blank, or else what it does, if it is built in. `None` for a script with no name.
pub fn step_label(name: Option<&str>, operation: Option<Operation>) -> Option<&str> {
    name.map(str::trim)
        .filter(|name| !name.is_empty())
        .or_else(|| operation.map(Operation::name))
}

/// A script and the values a step runs it with. The same script may run in several steps
/// with different values.
#[derive(Clone, Debug)]
pub struct StepScript {
    pub source: Handle<ScriptSource>,
    /// Values for the script's parameters, by name. Parameters left out take their defaults.
    pub values: Vec<(String, f64)>,
}

impl PipelineStep {
    /// A step running `script` with its parameters' defaults.
    pub fn new(script: Handle<ScriptSource>) -> Self {
        Self {
            name: None,
            enabled: true,
            kind: StepKind::Script(StepScript {
                source: script,
                values: Vec::new(),
            }),
        }
    }

    /// A step doing `operation`.
    pub fn built_in(operation: Operation) -> Self {
        Self {
            name: None,
            enabled: true,
            kind: StepKind::BuiltIn(operation),
        }
    }

    /// Its script, if it runs one.
    pub fn script(&self) -> Option<&StepScript> {
        match &self.kind {
            StepKind::Script(script) => Some(script),
            StepKind::BuiltIn(_) => None,
        }
    }

    /// Its script to change, if it runs one.
    pub fn script_mut(&mut self) -> Option<&mut StepScript> {
        match &mut self.kind {
            StepKind::Script(script) => Some(script),
            StepKind::BuiltIn(_) => None,
        }
    }

    /// What it does, if it is built in.
    pub fn operation(&self) -> Option<Operation> {
        match &self.kind {
            StepKind::Script(_) => None,
            StepKind::BuiltIn(operation) => Some(*operation),
        }
    }

    /// What it goes by: see [`step_label`].
    pub fn label(&self) -> Option<&str> {
        step_label(self.name.as_deref(), self.operation())
    }

    /// Names it `name`, or clears its name if that is blank.
    pub fn rename(&mut self, name: String) {
        self.name = (!name.trim().is_empty()).then_some(name);
    }

    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// This step with `values` for its script's parameters.
    pub fn with_values<'a>(mut self, values: impl IntoIterator<Item = (&'a str, f64)>) -> Self {
        if let Some(script) = self.script_mut() {
            script.values = values
                .into_iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect();
        }
        self
    }
}

/// A pipeline as written in its file.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct PipelineFile {
    steps: Vec<StepFile>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
enum StepFile {
    Script {
        /// The script's asset path, from the asset folder.
        script: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        values: BTreeMap<String, f64>,
        #[serde(default = "enabled")]
        enabled: bool,
    },
    BuiltIn {
        operation: Operation,
        #[serde(default)]
        name: Option<String>,
        #[serde(default = "enabled")]
        enabled: bool,
    },
}

fn enabled() -> bool {
    true
}

#[derive(TypePath, Default)]
pub(super) struct PipelineLoader;

#[derive(Debug, thiserror::Error)]
pub(super) enum PipelineLoadError {
    #[error("cannot read the pipeline: {0}")]
    Io(#[from] std::io::Error),
    #[error("the pipeline is not valid RON: {0}")]
    Ron(#[from] ron::error::SpannedError),
}

impl AssetLoader for PipelineLoader {
    type Asset = Pipeline;
    type Settings = ();
    type Error = PipelineLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        load_context: &mut LoadContext<'_>,
    ) -> Result<Pipeline, PipelineLoadError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let file: PipelineFile = ron::de::from_bytes(&bytes)?;
        let steps = file
            .steps
            .into_iter()
            .map(|step| match step {
                StepFile::Script {
                    script,
                    name,
                    values,
                    enabled,
                } => PipelineStep {
                    name,
                    enabled,
                    kind: StepKind::Script(StepScript {
                        source: load_context.load(script),
                        values: values.into_iter().collect(),
                    }),
                },
                StepFile::BuiltIn {
                    operation,
                    name,
                    enabled,
                } => PipelineStep {
                    name,
                    enabled,
                    kind: StepKind::BuiltIn(operation),
                },
            })
            .collect();
        Ok(Pipeline { steps })
    }

    fn extensions(&self) -> &[&str] {
        &[PIPELINE_EXTENSION]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step goes by its name, or else its operation; a blank name is none.
    #[test]
    fn a_step_goes_by_its_name_or_its_operation() {
        let mut step = PipelineStep::built_in(Operation::TrueDistances);
        assert_eq!(step.label(), Some("true distances"));
        step.rename(" mend ".into());
        assert_eq!(step.label(), Some("mend"));
        step.rename("  ".into());
        assert_eq!(
            (step.name.as_deref(), step.label()),
            (None, Some("true distances"))
        );
        assert_eq!(PipelineStep::new(Handle::default()).label(), None);
    }

    #[test]
    fn steps_read_with_their_defaults() {
        let file: PipelineFile = ron::from_str(
            r#"(
                steps: [
                    Script(script: "scripts/offset.distill.wesl", name: Some("grow"), values: { "amount": 0.1 }),
                    Script(script: "scripts/ripple.distill.wesl", enabled: false),
                    BuiltIn(operation: TrueDistances),
                ],
            )"#,
        )
        .unwrap();
        assert_eq!(
            file,
            PipelineFile {
                steps: vec![
                    StepFile::Script {
                        script: "scripts/offset.distill.wesl".into(),
                        name: Some("grow".into()),
                        values: [("amount".to_string(), 0.1)].into(),
                        enabled: true,
                    },
                    StepFile::Script {
                        script: "scripts/ripple.distill.wesl".into(),
                        name: None,
                        values: BTreeMap::new(),
                        enabled: false,
                    },
                    StepFile::BuiltIn {
                        operation: Operation::TrueDistances,
                        name: None,
                        enabled: true,
                    },
                ],
            }
        );
    }

    #[test]
    fn the_example_pipelines_read() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/pipelines");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            let file: PipelineFile =
                ron::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(!file.steps.is_empty(), "{}", path.display());
        }
    }
}

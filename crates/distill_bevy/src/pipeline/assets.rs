//! Pipelines as Bevy assets: `.pipeline.ron` files listing steps, each a script with its
//! values. Loading a pipeline loads its scripts too.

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

/// A script and the values it runs with. The same script may run in several steps with
/// different values.
#[derive(Clone, Debug)]
pub struct PipelineStep {
    pub script: Handle<ScriptSource>,
    /// What the step is called, if it is named; otherwise it goes by its script's file.
    /// Changing it does not rerun the pipeline.
    pub name: Option<String>,
    /// Values for the script's parameters, by name. Parameters left out take their defaults.
    pub values: Vec<(String, f64)>,
    /// A step switched off passes its input through.
    pub enabled: bool,
}

impl PipelineStep {
    pub fn new(script: Handle<ScriptSource>) -> Self {
        Self {
            script,
            name: None,
            values: Vec::new(),
            enabled: true,
        }
    }

    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn with_values<'a>(mut self, values: impl IntoIterator<Item = (&'a str, f64)>) -> Self {
        self.values = values
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect();
        self
    }
}

/// A pipeline as written in its file. Steps are an enum so built-in steps can join scripts.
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
                    script: load_context.load(script),
                    name,
                    values: values.into_iter().collect(),
                    enabled,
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

    #[test]
    fn steps_read_with_their_defaults() {
        let file: PipelineFile = ron::from_str(
            r#"(
                steps: [
                    Script(script: "scripts/offset.distill.wesl", name: Some("grow"), values: { "amount": 0.1 }),
                    Script(script: "scripts/ripple.distill.wesl", enabled: false),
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

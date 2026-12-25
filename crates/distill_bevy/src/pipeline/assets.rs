//! Pipelines as Bevy assets: their steps, scripts with their values and built-in ones. They
//! are made in memory; [`distill_core::object`] is how they are saved.

use bevy::prelude::*;
use distill_core::object::{Operation, step_label};

use crate::ScriptSource;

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
}

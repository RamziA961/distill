//! Pipelines as Bevy assets: their steps, which run scripts or built-in operations. They are
//! made in memory; [`distill_core::object`] is how they are saved.

use bevy::prelude::*;
use distill_core::object::{BuiltIn, Operation, step_label};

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
    /// A script, whose text holds the values of its parameters.
    Script(Handle<ScriptSource>),
    BuiltIn(BuiltIn),
}

impl PipelineStep {
    /// A step running `script`.
    pub fn new(script: Handle<ScriptSource>) -> Self {
        Self {
            name: None,
            enabled: true,
            kind: StepKind::Script(script),
        }
    }

    /// A step doing `operation`, with the values that a new one has.
    pub fn built_in(operation: Operation) -> Self {
        Self {
            name: None,
            enabled: true,
            kind: StepKind::BuiltIn(BuiltIn::new(operation)),
        }
    }

    /// Its script, if it runs one.
    pub fn script(&self) -> Option<&Handle<ScriptSource>> {
        match &self.kind {
            StepKind::Script(script) => Some(script),
            StepKind::BuiltIn(_) => None,
        }
    }

    /// What it does, if it is built in.
    pub fn operation(&self) -> Option<Operation> {
        match &self.kind {
            StepKind::Script(_) => None,
            StepKind::BuiltIn(built_in) => Some(built_in.operation()),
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

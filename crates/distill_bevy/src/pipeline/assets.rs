//! Pipelines as Bevy assets. A pipeline is a list of steps, which run scripts or built-in
//! operations. These assets only exist in memory; [`distill_core::object`] saves them.

use bevy::prelude::*;
use distill_core::object::{BuiltIn, Operation, step_label};

use crate::ScriptSource;

/// A list of steps, which run one after another. Each reads the field that the one before it wrote,
/// so their order matters.
///
/// This is a Bevy asset that only exists in memory. [`distill_core::object`] saves it.
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct Pipeline {
    /// The steps, in the order in which they run.
    pub steps: Vec<PipelineStep>,
}

/// One step of a [`Pipeline`].
#[derive(Clone, Debug)]
pub struct PipelineStep {
    /// The step's name, if it has one. Without a name, the step is shown by its script's file or
    /// its operation. Changing the name does not run the pipeline again.
    pub name: Option<String>,
    /// A step that is switched off passes its input through.
    pub enabled: bool,
    /// What the step runs.
    pub kind: StepKind,
}

/// What a step runs.
#[derive(Clone, Debug)]
pub enum StepKind {
    /// A script, whose text holds the values of its parameters.
    Script(Handle<ScriptSource>),
    /// An operation that is part of distill, with its values.
    BuiltIn(BuiltIn),
}

impl PipelineStep {
    /// A step that runs `script`.
    pub fn new(script: Handle<ScriptSource>) -> Self {
        Self {
            name: None,
            enabled: true,
            kind: StepKind::Script(script),
        }
    }

    /// A step that does `operation`, with the values that a new one starts with.
    pub fn built_in(operation: Operation) -> Self {
        Self {
            name: None,
            enabled: true,
            kind: StepKind::BuiltIn(BuiltIn::new(operation)),
        }
    }

    /// The step's script, if it runs one.
    pub fn script(&self) -> Option<&Handle<ScriptSource>> {
        match &self.kind {
            StepKind::Script(script) => Some(script),
            StepKind::BuiltIn(_) => None,
        }
    }

    /// The step's operation, if it is built in.
    pub fn operation(&self) -> Option<Operation> {
        match &self.kind {
            StepKind::Script(_) => None,
            StepKind::BuiltIn(built_in) => Some(built_in.operation()),
        }
    }

    /// What to call the step: see [`step_label`].
    pub fn label(&self) -> Option<&str> {
        step_label(self.name.as_deref(), self.operation())
    }

    /// What to call the step in a message, such as `1 (grow)`. It is at `index` in its pipeline,
    /// counted from 0, but people count from 1.
    pub fn numbered(&self, index: usize) -> String {
        match self.label() {
            Some(name) => format!("{} ({name})", index + 1),
            None => (index + 1).to_string(),
        }
    }

    /// Names the step `name`, or removes its name if `name` is blank.
    pub fn rename(&mut self, name: String) {
        self.name = (!name.trim().is_empty()).then_some(name);
    }

    /// The same step, called `name`.
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step is called by its name or, without one, by its operation. A blank name counts as
    /// none.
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

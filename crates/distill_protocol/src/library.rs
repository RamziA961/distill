//! The library modules that scripts import, described so that an agent can learn from them and
//! reuse them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The library: the modules that a script can import, as `distill::<name>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Library {
    /// The modules, with everything in them that a script can use.
    pub modules: Vec<LibraryModule>,
    /// The ready-made steps, which can be added by name.
    pub steps: Vec<LibraryStep>,
}

/// A ready-made step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryStep {
    /// The name to give `add_step` as `ready_made`.
    pub name: String,
    /// What the step does.
    pub does: String,
    /// When to use the step, and what to know about it.
    pub when: String,
}

/// A library module, as described to a script's author.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryModule {
    /// The module's name. A script imports from it as `distill::<name>`.
    pub name: String,
    /// What the module is for, taken from the first paragraph of its opening comment.
    pub description: String,
    /// How to import from the module, its opening comment, and every item that a script can use,
    /// with its docs and signature.
    pub reference: String,
}

//! The library modules scripts import, for a model to learn from and reuse.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The library: the modules a script may import, as `distill::<name>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Library {
    pub modules: Vec<LibraryModule>,
    /// The steps that come ready made, to add by name.
    pub steps: Vec<LibraryStep>,
}

/// A step that comes ready made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryStep {
    /// What `add_step` takes as `ready_made`.
    pub name: String,
    pub does: String,
    /// When to use it, and what to know of it.
    pub when: String,
}

/// A library module, as a script author reads it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryModule {
    /// The module's name: a script imports from it as `distill::<name>`.
    pub name: String,
    /// What it is for: the first paragraph of its opening comment.
    pub description: String,
    /// How to import from it, its opening comment, and each item a script may use, with
    /// its docs and signature.
    pub reference: String,
}

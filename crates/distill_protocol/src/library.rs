//! The library modules scripts import, for a model to learn from and reuse.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The library: the modules a script may import, as `distill::<name>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Library {
    pub modules: Vec<LibraryModule>,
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

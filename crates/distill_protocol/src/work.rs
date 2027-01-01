//! Work that the app does in its own time, and that a client asks about later.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Paths, Status};

/// What the app should do in its own time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartParams {
    /// The method to call, such as [`crate::method::RENDER`].
    pub method: String,
    /// Its parameters, if it takes any.
    #[serde(default)]
    pub params: Option<Value>,
    /// Whether to wait for the steps of the pipeline too.
    #[serde(default)]
    pub steps: WaitForSteps,
}

/// Whether some work waits until the steps of the pipeline have run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitForSteps {
    #[default]
    No,
    /// The method is only called once they have run. It then sees every change made before it.
    Before,
    /// The work is only done once they have run. The status that it ends with then has
    /// their errors, and can also have the changes that were started after it.
    After,
}

/// Work that was started. A window counts its work from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Work {
    /// Its number.
    pub work: usize,
}

/// How far some work has got.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Progress {
    /// It is not done. This is what it waits for, in words.
    Waiting(String),
    Done(Box<Finished>),
}

/// Work that is done.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Finished {
    /// What the method answered. For an export, this is what it wrote.
    pub answer: Value,
    /// The app's status at the end. For work that waits for the steps before it calls the method,
    /// it is the status at that time.
    pub status: Status,
}

/// The paths in the method's own parameters are resolved when it is called.
impl Paths for StartParams {
    fn paths(&mut self) -> Vec<&mut PathBuf> {
        let Self {
            method: _,
            params: _,
            steps: _,
        } = self;
        Vec::new()
    }
}

impl Paths for Work {
    fn paths(&mut self) -> Vec<&mut PathBuf> {
        let Self { work: _ } = self;
        Vec::new()
    }
}

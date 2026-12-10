//! The app's status: the open object and how its pipeline went.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The open object, its pipeline and the frame time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// The open object, if one is open.
    pub object: Option<ObjectStatus>,
    /// The open object's pipeline, once its model is there.
    pub pipeline: Option<PipelineStatus>,
    /// How long a frame takes, smoothed, in milliseconds.
    pub frame_time_ms: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ObjectStatus {
    /// Its file name.
    pub name: String,
    /// Where it is saved; none until it is.
    pub path: Option<PathBuf>,
    /// Whether its steps differ from those last opened or saved.
    pub unsaved: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PipelineStatus {
    /// The steps, in the order they run, counted from 0.
    pub steps: Vec<StepStatus>,
    /// The step whose output the preview shows; none for the result.
    pub preview: Option<usize>,
    /// Why the pipeline could not run at all, if it could not.
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StepStatus {
    pub name: Option<String>,
    /// A step off passes its input through.
    pub enabled: bool,
    /// Why its script's latest version does not compile. The last version that compiled
    /// keeps running.
    pub compile_error: Option<CompileError>,
    /// Why it could not run with its values; it then passes its input through.
    pub step_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompileError {
    pub message: String,
    /// The line of the script it is on, counted from 1, when it is in the script's own
    /// code.
    pub line: Option<u32>,
}

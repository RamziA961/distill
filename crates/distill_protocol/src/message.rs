//! What a client and the app send each other, however they are connected.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A call to one of the app's methods (see [`crate::method`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// The method's name, one of those in [`crate::method`].
    pub method: String,
    /// The method's parameters, if it takes any.
    #[serde(default)]
    pub params: Option<Value>,
    /// Where relative paths in `params` start, which is the folder that the client runs in.
    /// Without it, the app refuses them (see [`crate::Paths`]).
    #[serde(default)]
    pub folder: Option<PathBuf>,
}

/// What the app answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// The method's result. Which type it is depends on the method.
    Result(Value),
    /// The app did not do it.
    Error(Refusal),
}

/// Why the app did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Refusal {
    /// One of the crate's error codes, such as [`crate::NOT_READY`], or one of JSON-RPC's.
    pub code: i16,
    /// The reason, for a person or an agent to read.
    pub message: String,
}

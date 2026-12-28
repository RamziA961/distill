//! Format 1 of `settings.json`. What the user has not changed is left out.

use serde::{Deserialize, Serialize};

/// Everything in the file.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Settings {
    #[serde(
        default,
        serialize_with = "distill_format::bare::serialize",
        deserialize_with = "distill_format::bare::deserialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub agents: Option<Agents>,
}

/// What agents may do.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Agents {
    #[serde(
        default,
        serialize_with = "distill_format::bare::serialize",
        deserialize_with = "distill_format::bare::deserialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled: Option<bool>,
    #[serde(
        default,
        serialize_with = "distill_format::bare::serialize",
        deserialize_with = "distill_format::bare::deserialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_windows: Option<usize>,
}

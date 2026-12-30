//! Format 1 of the settings. What the user has not changed is left out.

use serde::{Deserialize, Serialize};

/// Everything that is stored.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Settings {
    #[serde(
        default,
        serialize_with = "distill_format::bare::serialize",
        deserialize_with = "distill_format::bare::deserialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub grid: Option<Grid>,
    #[serde(
        default,
        serialize_with = "distill_format::bare::serialize",
        deserialize_with = "distill_format::bare::deserialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub agents: Option<Agents>,
}

/// The grid of voxels.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Grid {
    #[serde(
        default,
        serialize_with = "distill_format::bare::serialize",
        deserialize_with = "distill_format::bare::deserialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub detail: Option<u32>,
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

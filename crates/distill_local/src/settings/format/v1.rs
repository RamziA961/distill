//! Format 1 of `settings.json`. What the user has not changed is left out.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct Settings {
    #[serde(
        default,
        with = "distill_format::bare",
        skip_serializing_if = "Option::is_none"
    )]
    pub agents: Option<Agents>,
}

#[derive(Serialize, Deserialize)]
pub struct Agents {
    #[serde(
        default,
        with = "distill_format::bare",
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled: Option<bool>,
    #[serde(
        default,
        with = "distill_format::bare",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_windows: Option<usize>,
}

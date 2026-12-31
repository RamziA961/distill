//! Format 1 of `object.ron`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Everything in the file, except for the mesh, which has a file of its own.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Object {
    pub format: u32,
    pub source: Source,
    /// How long one model unit is, if the user has set the model's size.
    #[serde(
        default,
        serialize_with = "distill_format::bare::serialize",
        deserialize_with = "distill_format::bare::deserialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub model_unit: Option<ModelUnit>,
    /// The texts of the modules that scripts import from, by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modules: BTreeMap<String, String>,
    /// The steps come last, as scripts are long.
    pub steps: Vec<Step>,
}

/// What the steps start from.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub enum Source {
    /// The name of the `.glb` file in the zip that holds the mesh.
    Mesh(String),
    /// Nothing, in a work box whose sides have this length.
    Blank { size: f32 },
}

/// How long one model unit is in reality.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct ModelUnit {
    pub length: f32,
    pub unit: LengthUnit,
}

/// A unit that the user can choose for lengths.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub enum LengthUnit {
    Millimetres,
    Centimetres,
    Metres,
    Inches,
}

/// A step, with either `script` or `built_in` set.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct Step {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default = "enabled")]
    pub enabled: bool,
    #[serde(
        default,
        serialize_with = "distill_format::bare::serialize",
        deserialize_with = "distill_format::bare::deserialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub built_in: Option<Operation>,
    /// The values of a built-in step's settings. For a script, these are values of its
    /// parameters, which only objects saved before 2026-12-26 have.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, f64>,
    /// The script comes last, so that a step's settings can be read before it.
    #[serde(
        default,
        serialize_with = "distill_format::bare::serialize",
        deserialize_with = "distill_format::bare::deserialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub script: Option<String>,
}

fn enabled() -> bool {
    true
}

/// What a built-in step does.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub enum Operation {
    TrueDistances,
    RemoveCrumbs,
}

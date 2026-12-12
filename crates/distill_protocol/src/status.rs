//! The app's status: the open object and how its pipeline went.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What to put in the status beyond what it always holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusParams {
    /// Each step's whole script, which can be long.
    #[serde(default)]
    pub scripts: bool,
}

/// The open object, its model's size, its pipeline and the frame time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// The open object, if one is open.
    pub object: Option<ObjectStatus>,
    /// The open object's model and the grid its SDF is sampled on, once it is there.
    pub model: Option<ModelStatus>,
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
    /// The change `undo` would take back, if there is one.
    pub undo: Option<String>,
    /// The change `redo` would put back, if there is one.
    pub redo: Option<String>,
}

/// Sizes are in model units: the mesh's own, in which scripts work and meshes export. The
/// view scales the model to fit, which changes none of them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelStatus {
    /// The source mesh's bounds.
    pub bounds: Bounds,
    /// The grid the SDF is sampled on, once the mesh is voxelized.
    pub grid: Option<Grid>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// `max - min`.
    pub size: [f32; 3],
}

impl Bounds {
    pub fn new(min: [f32; 3], max: [f32; 3]) -> Self {
        Self {
            min,
            max,
            size: std::array::from_fn(|axis| max[axis] - min[axis]),
        }
    }
}

/// A box of cubic voxels around the mesh, with room on each side for steps that grow it.
/// Details finer than a voxel are lost, and a wall thinner than about two voxels may break
/// up. More room means larger voxels, as the grid keeps its number of voxels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Grid {
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// Voxels along each axis.
    pub resolution: [u32; 3],
    /// A voxel's side.
    pub voxel_size: f32,
    /// The room left beyond the mesh's bounds on each side, in model units: as far as the
    /// enabled steps say they reach with `override reach`, together, plus `grown`.
    pub room: Sides,
    /// Room added on sides the result came close to, though no step said it would reach
    /// there. It is found only after a run, which then runs again on a larger grid: a step
    /// that moves the surface outward, or turns or moves the model, should say how far.
    pub grown: Sides,
    /// Faces the result still reaches with all the room a side may have, such as "-x" or
    /// "+y": the result is cut off there. A result that runs on for ever past a side, such
    /// as a ground plane, is cut there with no room grown: bound it with a box to keep it
    /// in the grid.
    pub cut: Vec<String>,
}

/// A distance on each side of a box, in model units: `low` below its minimum on each axis,
/// `high` above its maximum.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sides {
    pub low: [f32; 3],
    pub high: [f32; 3],
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PipelineStatus {
    /// Whether the SDF is what the pipeline now asks for: every script compiled as it
    /// stands and every step run. After a change it is false for a frame or more; read
    /// errors and look once it is true.
    pub settled: bool,
    /// The steps, in the order they run, counted from 0.
    pub steps: Vec<StepStatus>,
    /// The step whose output the preview shows; none for the result.
    pub preview: Option<usize>,
    /// Why the pipeline could not run at all, if it could not.
    pub error: Option<String>,
    /// How steep the result is: the most its value changes per voxel width, between
    /// neighbouring voxels or along its gradient. A true distance is about 1. Over 1, a step made
    /// the field steeper than a distance, by scaling it, twisting or bending space, or
    /// displacing the surface: the surface is where it is, but steps that read `d` as a
    /// distance (offsets, shells, smooth blends) come out uneven, and the preview draws it
    /// more slowly. Past 8 it may show holes.
    pub steepness: f32,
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
    /// The parameters of the last version of its script that compiled, with the values
    /// the step gives them.
    pub parameters: Vec<Parameter>,
    /// Values the step gives names that are not parameters of its script. The step cannot
    /// run with them; its step error says so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unknown_values: Vec<(String, f64)>,
    /// Its script, when asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
}

/// An `override` declaration in a step's script.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Parameter {
    pub name: String,
    /// Its WGSL type: `f32`, `i32`, `u32` or `bool` (0 or 1).
    #[serde(rename = "type")]
    pub ty: String,
    /// The value it takes when the step gives none, if written as a plain number.
    pub default: Option<f64>,
    /// Whether it has no default, so the step must give a value.
    pub required: bool,
    /// The value the step gives it, if any.
    pub value: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompileError {
    pub message: String,
    /// The line of the script it is on, counted from 1, when it is in the script's own
    /// code.
    pub line: Option<u32>,
}

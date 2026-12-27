//! The app's status: the open object and how its pipeline went.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use strum::EnumIter;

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
    /// How long between frames, smoothed, in milliseconds: about 100 while nothing changes, as
    /// the window is then drawn only ten times a second.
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
    /// The source mesh's bounds, or the work box's of an object with no mesh.
    pub bounds: Bounds,
    /// The side of the box an object with no mesh is worked on in; left out for one with a
    /// mesh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_box: Option<f32>,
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
    /// result goes past them, found before the mesh is voxelized by a rough look at the
    /// result, or after a run for detail finer than the look sees, which then runs again on
    /// a larger grid. More room means larger voxels.
    pub room: Sides,
    /// Faces the result still reaches with all the room a side may have, such as "-x" or
    /// "+y", or reached again after being given it: the result is cut off there. A result
    /// that runs on for ever past a side, such as a ground plane, is cut there with no room:
    /// bound it with a box to keep it in the grid.
    pub cut: Vec<String>,
    /// Set when the mesh is voxelized coarser than the resolution set, as its exact values
    /// near the surface, or those its steps hold, would pass the memory allowed for them.
    /// Its voxels are then larger, and details finer than one are lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coarsened: Option<Coarsened>,
}

/// Why and how far a mesh is voxelized coarser than the resolution set. Steps that read
/// `d` deep inside the surface or far outside it, as a thick shell or a large offset does,
/// take more memory the further they read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Coarsened {
    /// Voxels along the grid's longest side, as set.
    pub resolution_set: u32,
    /// Voxels along its longest side, as used instead.
    pub resolution_used: u32,
    /// The bricks of exact values the mesh or its steps took at the resolution before,
    /// and the most allowed.
    pub bricks: u32,
    pub most_bricks: u32,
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

/// What a built-in step does: work no script can, as a script runs at each point on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    /// Measures the distances again from the surface as the steps before left it, which stays
    /// where it is. For before a shell or an offset, after a step that bent them: a twist, a
    /// bend, ripples, noise, a smooth join, `ellipsoid` or a wrong scale.
    TrueDistances,
    /// Removes small separate pieces of the solid, such as crumbs left by a web, a cut or a
    /// lattice, or stray parts of an imported mesh. A piece is removed if it has less than
    /// `percent` of the largest one's volume: 1 to start with, and at 100 only the largest stays.
    /// The surface of the rest stays as it is.
    RemoveCrumbs,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StepStatus {
    pub name: Option<String>,
    /// What it does, if it is built in; otherwise it runs a script.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_in: Option<Operation>,
    /// A step off passes its input through.
    pub enabled: bool,
    /// Why its script's latest version does not compile. The last version that compiled
    /// keeps running.
    pub compile_error: Option<CompileError>,
    /// Why it could not run with its values; it then passes its input through.
    pub step_error: Option<String>,
    /// Whether its surface came further from its input's surface than the field holds
    /// exact values, even after giving it more: there its output is interpolated from
    /// values 8 voxels apart, so its surface may sit off by a voxel or more, or have holes,
    /// and measurements there are approximate.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub leaked: bool,
    /// The parameters its script declares, whether or not it compiles, or the values that a
    /// built-in step has.
    pub parameters: Vec<Parameter>,
    /// Its script, when asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
}

/// An `override` declaration in a step's script, or a value of a built-in step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Parameter {
    pub name: String,
    /// Its WGSL type: `f32`, `i32`, `u32` or `bool` (0 or 1).
    #[serde(rename = "type")]
    pub ty: String,
    /// Its value, unless there is none or it is worked out from other parameters.
    pub value: Option<f64>,
    /// How the script works its value out, such as `a * 2.0`, if it is not written as a
    /// number: change it in the script.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    /// Whether it has no value, so the step cannot run until it is given one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// What the values 0, 1 and on are called, if it is a choice between them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// The least that `set_value` sets it to, if there is one. The script may hold any value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// The most that `set_value` sets it to, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompileError {
    pub message: String,
    /// The line of the script it is on, counted from 1, when it is in the script's own
    /// code.
    pub line: Option<u32>,
}

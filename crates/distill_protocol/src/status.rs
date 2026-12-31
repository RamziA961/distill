//! The app's status: the open object, and the results of running its pipeline.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use strum::EnumIter;

use crate::ValueUnit;

/// What to include in the status besides what it always contains.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusParams {
    /// Whether to include the whole script of each step, and the text of each module, which can be
    /// long.
    #[serde(default)]
    pub scripts: bool,
}

/// The open object, the size of its model, its pipeline and the frame time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// The open object, if one is open.
    pub object: Option<ObjectStatus>,
    /// The open object's model and the grid that its SDF is sampled on, once they are ready.
    pub model: Option<ModelStatus>,
    /// The open object's pipeline, once its model is ready.
    pub pipeline: Option<PipelineStatus>,
    /// The time between frames in milliseconds, smoothed. It is about 100 while nothing changes,
    /// because the window is then drawn only ten times a second.
    pub frame_time_ms: Option<f64>,
}

/// The open object: its file, and what can be undone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ObjectStatus {
    /// The object's file name.
    pub name: String,
    /// Where the object is saved, or none if it has not been saved yet.
    #[serde(serialize_with = "crate::paths::as_text::optional")]
    #[schemars(with = "Option<PathBuf>")]
    pub path: Option<PathBuf>,
    /// Whether the steps have changed since the object was last opened or saved.
    pub unsaved: bool,
    /// The change that `undo` would undo, if there is one.
    pub undo: Option<String>,
    /// The change that `redo` would redo, if there is one.
    pub redo: Option<String>,
}

/// The size of the model and its grid. Sizes are in model units, which are the units of the mesh
/// itself. Scripts work in these units. Meshes are exported in them too, unless `set_size` has
/// given it a size. The view scales the model to fit, but that does not change any of these values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelStatus {
    /// The bounds of the source mesh, or of the work box for an object with no mesh.
    pub bounds: Bounds,
    /// The side of the box in which an object with no mesh is worked on. Left out for an object
    /// with a mesh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_box: Option<f32>,
    /// The grid that the SDF is sampled on, once the mesh is voxelized.
    pub grid: Option<Grid>,
}

/// A box around something, given by its lowest and highest corner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// `max - min`.
    pub size: [f32; 3],
}

impl Bounds {
    /// The box from `min` to `max`.
    pub fn new(min: [f32; 3], max: [f32; 3]) -> Self {
        Self {
            min,
            max,
            size: std::array::from_fn(|axis| max[axis] - min[axis]),
        }
    }
}

/// A box of cubic voxels around the mesh, with room on each side for steps that make it larger.
/// Details finer than a voxel are lost, and a wall thinner than about two voxels may break up.
/// Room adds voxels of the same size. They only get larger if the grid would be too large.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Grid {
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// The number of voxels along each axis.
    pub resolution: [u32; 3],
    /// The length of a voxel's sides.
    pub voxel_size: f32,
    /// The room beyond the mesh's bounds on each side, in model units, which is as far as the
    /// result reaches past them. It is found by a rough look at the result before the mesh is
    /// voxelized. If a run then finds finer detail that reaches further, the steps run again on
    /// a larger grid.
    pub room: Sides,
    /// The faces of the grid at which the result is cut off, such as "-x" or "+y". The result
    /// still reaches these faces even with the most room a side can have, or it reached them
    /// again after getting more room. A result that never ends on some side, such as a ground
    /// plane, is cut off there without getting any room. Bound it with a box to keep it in the
    /// grid.
    pub cut: Vec<String>,
    /// The faces of the grid, such as "-x" or "+y", past which something seems to lie
    /// just outside the grid. Such a part is missing from renders, measurements and exports.
    /// Move it closer to the rest, or connect it. Only parts within about a voxel of a face are
    /// noticed.
    #[serde(default)]
    pub parts_may_be_missing_past: Vec<String>,
    /// Set when the mesh is voxelized more coarsely than the resolution setting asks for. This
    /// happens when the exact values near the surface, for the mesh or for its steps, would need
    /// more memory than is allowed. The voxels are then larger, and details finer than a voxel
    /// are lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coarsened: Option<Coarsened>,
}

/// Why a mesh is voxelized more coarsely than the resolution setting asks for, and by how much.
/// Steps that read `d` deep inside the surface or far outside it, such as a thick shell or a
/// large offset, take more memory the further they read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Coarsened {
    /// The number of voxels along the grid's longest side, as set.
    pub resolution_set: u32,
    /// The number of voxels along the grid's longest side that is used instead.
    pub resolution_used: u32,
    /// The number of bricks of exact values that the mesh or its steps took at the previous
    /// resolution.
    pub bricks: u32,
    /// The most bricks that are allowed.
    pub most_bricks: u32,
}

/// A distance on each side of a box, in model units. `low` is below the box's minimum on each
/// axis, and `high` is above its maximum.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sides {
    pub low: [f32; 3],
    pub high: [f32; 3],
}

/// How the steps of the open object are doing: whether they have all run, and what each one is and
/// does.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PipelineStatus {
    /// Whether the SDF is up to date with the pipeline: every script has compiled or failed to, and
    /// every step that can run has run. After a change, this is false for at least a frame. Wait
    /// until it is true before reading errors or looking at the result.
    pub settled: bool,
    /// The steps, in the order in which they run, counted from 0.
    pub steps: Vec<StepStatus>,
    /// The modules that the steps share, by name. Left out if there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<ModuleStatus>,
    /// The step whose output the preview shows, or none if it shows the result.
    pub preview: Option<usize>,
    /// Whether the model is not what these steps make, because one of them is broken. It is then
    /// still the model from when all steps last worked. If they never have, it is only what they
    /// start from. This includes renders and measurements. Exports are refused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outdated: bool,
    /// Why the pipeline could not run at all, if that happened.
    pub error: Option<String>,
    /// How steep the result is: the most that its value changes over the width of a voxel,
    /// either between neighbouring voxels or along its gradient. A true distance has a steepness
    /// of about 1. More than 1 means that a step made the field steeper than a distance, by
    /// scaling it, twisting or bending space, or displacing the surface. The surface is still in
    /// the right place, but steps that use `d` as a distance (offsets, shells, smooth blends)
    /// give uneven results, and the preview is drawn more slowly. Above 8, the preview may show
    /// holes.
    pub steepness: f32,
}

/// What a built-in step does. These are operations that a script cannot do, as a script works on
/// each point separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq, EnumIter, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    /// Measures every distance again from the surface that the steps before left, without moving
    /// that surface. Use it before a shell or an offset, when an earlier step has bent the
    /// distances: a twist, a bend, ripples, noise, a smooth join, `ellipsoid` or a wrong scale.
    TrueDistances,
    /// Removes small separate pieces of the solid, such as crumbs left by a web, a cut or a
    /// lattice, or stray parts of an imported mesh. A piece is removed if its volume is less
    /// than `percent` of the largest piece's volume. `percent` starts at 1, and at 100 only the
    /// largest piece stays. The surface of the remaining pieces does not change.
    RemoveCrumbs,
}

/// One step of the pipeline: what it runs, with which values, and what went wrong with it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StepStatus {
    /// The step's name, if it has one.
    pub name: Option<String>,
    /// The operation of a built-in step. A step without one runs a script.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_in: Option<Operation>,
    /// Whether the step is on. A step that is off passes its input through.
    pub enabled: bool,
    /// Why the script does not compile. The model then stays as it was: see `outdated`.
    pub compile_error: Option<CompileError>,
    /// Why the step cannot run with its current values. The model then stays as it was: see
    /// `outdated`.
    pub step_error: Option<String>,
    /// Whether the step moved the surface further than the field holds exact values for, even
    /// after it was given more of them. Where that happens, the output is interpolated from
    /// values 8 voxels apart. The surface there may be off by a voxel or more, or have holes,
    /// and measurements there are approximate.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub leaked: bool,
    /// The parameters that the script declares, whether or not it compiles, or the values of a
    /// built-in step. Those that it imports are with their module.
    pub parameters: Vec<Parameter>,
    /// The step's script, if asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
}

/// A module: parameters and functions that several steps share, by importing them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModuleStatus {
    /// The name that scripts import it by, as in `import object::<name>::radius;`.
    pub name: String,
    /// Why the module does not compile. The steps that use it are then broken too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compile_error: Option<CompileError>,
    /// The parameters that the module declares, whether or not it compiles.
    pub parameters: Vec<Parameter>,
    /// The module's text, if scripts were asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// An `override` declaration in a step's script or in a module, or a value of a built-in step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Parameter {
    /// The name that the script declares it with, which `set_value` takes.
    pub name: String,
    /// The parameter's WGSL type: `f32`, `i32`, `u32` or `bool` (0 or 1).
    #[serde(rename = "type")]
    pub ty: String,
    /// The parameter's value. Left out if it has none, or if it is worked out from other
    /// parameters.
    pub value: Option<f64>,
    /// The unit of the value, if it is a length with one. `set_value` can change it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<ValueUnit>,
    /// The formula that the script uses to work out the value, such as `a * 2.0`. Left out if
    /// the value is written as a number. To change a formula, edit the script.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    /// Whether the parameter still needs a value. The step cannot run until it is given one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// The names of the values 0, 1 and so on, if the parameter is a choice between them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// The smallest value that `set_value` accepts, if there is a limit. The script itself can
    /// hold any value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// The largest value that `set_value` accepts, if there is a limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// Why a script or a module does not compile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompileError {
    /// What is wrong.
    pub message: String,
    /// The line of the script or module where the mistake is, counted from 1. Left out if the
    /// mistake is not in one place, or if its place could not be found.
    pub line: Option<u32>,
}

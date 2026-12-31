//! Measures the model that the pipeline produces, for example to place things on it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Bounds, LengthUnit, Shape};

/// What to measure. All values are in model units. Several things can be asked at once, and the
/// answers to each list are in the same order as the list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeasureParams {
    /// The step, counted from 0, after which to measure the model. By default, the pipeline's
    /// result is measured. While a step is broken, this counts the steps that last worked. Use this to place a later step on what the steps before it made.
    #[serde(default)]
    pub step: Option<usize>,
    /// Regions in which to find the box around the solid.
    #[serde(default)]
    pub extents: Vec<Region>,
    /// Rays for which to find every crossing of the surface.
    #[serde(default)]
    pub rays: Vec<Ray>,
    /// Points at which to find the distance to the surface, which is negative inside.
    #[serde(default)]
    pub points: Vec<[f32; 3]>,
    /// Whether to give the solid's volume, in cubic model units. It shows how much material the
    /// model takes, or how much hollowing it saves.
    #[serde(default)]
    pub volume: bool,
    /// Whether to describe the solid as a whole: whether it is in one piece, whether it has
    /// closed spaces inside, what it rests on, and its size at heights from bottom to top. This
    /// costs far less than a render, and shows more reliably which parts touch.
    #[serde(default)]
    pub shape: bool,
}

/// A box of space, which is open on any side that is left out. `{}` is everywhere, and `{"min":
/// [null, 0.5, null]}` is everything above y = 0.5.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Region {
    /// The lowest x, y and z.
    #[serde(default)]
    pub min: [Option<f32>; 3],
    /// The highest x, y and z.
    #[serde(default)]
    pub max: [Option<f32>; 3],
}

/// A ray from `origin` along `direction`, which can have any length.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ray {
    /// Where the ray starts.
    pub origin: [f32; 3],
    /// Where it goes.
    pub direction: [f32; 3],
}

/// The answers, in the order asked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Measurement {
    /// For each region, the box around the solid within it, or none if there is no solid in it.
    pub extents: Vec<Option<Bounds>>,
    /// For each ray, every place within the grid where it crosses the surface, nearest first.
    /// The crossings alternate between entering the solid and leaving it, so the distances
    /// between them are the thicknesses of walls and the widths of gaps. The list is empty if
    /// the ray misses.
    pub rays: Vec<Vec<Hit>>,
    /// For each point, the distance to the surface, which is negative inside. Outside the grid,
    /// this is the value at the grid's edge, which is less than the true distance.
    pub distances: Vec<f32>,
    /// The solid's volume, if asked for. Voxels that the surface crosses count in part, so the
    /// volume is accurate even on a coarse grid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    /// The description of the solid as a whole, if asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
    /// The solid's size in reality, if `set_size` has given the model one. This is the size of
    /// an exported mesh. Everything else here is in model units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    /// The size of a voxel on the grid that was measured. Places on the surface are accurate to
    /// about one voxel.
    pub voxel_size: f32,
}

/// How large a solid is in reality.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Size {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// The unit of all three.
    pub unit: LengthUnit,
}

/// A place where a ray crosses the surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hit {
    /// The place itself.
    pub point: [f32; 3],
    /// The distance from the ray's origin.
    pub distance: f32,
    /// Whether the ray enters the solid here. If not, it leaves it.
    pub entering: bool,
    /// The direction that the surface faces here: a unit vector pointing out of the solid,
    /// perpendicular to the surface, taken from the field's gradient. A ray in the opposite
    /// direction crosses the wall by the shortest way. There is none where the field is flat.
    #[serde(default)]
    pub normal: Option<[f32; 3]>,
}

/// The most items of each kind that one measurement can ask for.
pub const MEASURE_LIMIT: usize = 4096;

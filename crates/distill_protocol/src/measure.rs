//! Measuring the model as the pipeline leaves it, for placing things on it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Bounds, Shape};

/// What to measure, all in model units. Ask several things at once: each list is answered
/// in its own order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MeasureParams {
    /// Measure the model as this step, counted from 0, leaves it, rather than the
    /// pipeline's result: to place a later step on what the steps before it made.
    #[serde(default)]
    pub step: Option<usize>,
    /// The box around the solid within each region.
    #[serde(default)]
    pub extents: Vec<Region>,
    /// Where each ray crosses the surface.
    #[serde(default)]
    pub rays: Vec<Ray>,
    /// The distance to the surface at each point: negative inside.
    #[serde(default)]
    pub points: Vec<[f32; 3]>,
    /// The solid's volume, in cubic model units: how much material it takes, or what a
    /// hollow saves.
    #[serde(default)]
    pub volume: bool,
    /// What the solid is like as a whole: whether it is in one piece, whether spaces are
    /// closed up in it, what it rests on, and its size at heights from bottom to top. Far cheaper than looking, and surer of what
    /// touches.
    #[serde(default)]
    pub shape: bool,
}

/// A box of space, open on any side left out: `{}` is everywhere, and
/// `{"min": [null, 0.5, null]}` everything above y = 0.5.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Region {
    #[serde(default)]
    pub min: [Option<f32>; 3],
    #[serde(default)]
    pub max: [Option<f32>; 3],
}

/// A ray from `origin` along `direction`, which need not be of unit length.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ray {
    pub origin: [f32; 3],
    pub direction: [f32; 3],
}

/// The answers, in the order asked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Measurement {
    /// Per region, the box around the solid in it; none where it holds no solid.
    pub extents: Vec<Option<Bounds>>,
    /// Per ray, every place it crosses the surface within the grid, nearest first, so they
    /// alternate between entering the solid and leaving it: the distances between them are
    /// the thicknesses of walls and the widths of gaps. Empty if it misses.
    pub rays: Vec<Vec<Hit>>,
    /// Per point, the distance to the surface, negative inside. Outside the grid it is the
    /// value at the grid's edge, so less than the true distance.
    pub distances: Vec<f32>,
    /// The solid's volume, if asked for. A voxel the surface crosses counts in part, so it
    /// is close even for a coarse grid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    /// The solid as a whole, if asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
    /// A voxel's side on the grid it was measured on: places on the surface are found to
    /// within about one.
    pub voxel_size: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hit {
    pub point: [f32; 3],
    /// How far from the ray's origin.
    pub distance: f32,
    /// Whether the ray enters the solid there, or leaves it.
    pub entering: bool,
    /// The way the surface faces there: a unit vector out of the solid, square to the
    /// surface, from the field's gradient. A ray in along its reverse crosses the wall the
    /// shortest way. None where the field is flat.
    #[serde(default)]
    pub normal: Option<[f32; 3]>,
}

/// The most of each kind one measurement may ask for.
pub const MEASURE_LIMIT: usize = 4096;

//! What a solid is like as a whole, in numbers: see [`Shape`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most pieces, and the most spaces, a [`Shape`] tells of, the largest.
pub const PIECES_TOLD: usize = 8;

/// How many cross sections a [`Shape`] gives.
pub const LEVELS: u32 = 8;

/// What the solid is like as a whole, with y up: whether it is in one piece, whether spaces
/// are closed up in it, what it rests on, and how it goes from bottom to top. Lengths are in model units, good to about a voxel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Shape {
    /// How many separate pieces it is in: 0 if there is no solid. More than one means a part
    /// floats, or that specks are left over. Crumbs of under eight voxels are not counted.
    pub piece_count: usize,
    /// The largest eight pieces, the largest first.
    pub pieces: Vec<Piece>,
    /// How many spaces inside it have no way out, where resin or powder would stay: 0 once
    /// every hollow has a hole. Those of under eight voxels are not counted, and a hole
    /// thinner than a voxel or two may be taken for closed.
    #[serde(default)]
    pub space_count: usize,
    /// The largest eight of those spaces, the largest first.
    #[serde(default)]
    pub spaces: Vec<Piece>,
    /// The largest piece's.
    pub center_of_mass: Option<[f64; 3]>,
    /// The rectangle around all of the largest piece within two voxels of its lowest point.
    pub base: Option<Base>,
    /// Eight level cuts, evenly spread from bottom to top.
    pub levels: Vec<Level>,
}

/// One piece of a solid, or one space inside it: the box around it and its volume.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Piece {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub volume: f64,
}

/// What a solid rests on, as the corners of a rectangle along x and z.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Base {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

/// A level cut through the solid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Level {
    pub y: f64,
    /// The corners of the rectangle around the cut, as x and z.
    pub min: [f64; 2],
    pub max: [f64; 2],
    /// How many separate parts it shows: three through a body and an arm on each side.
    pub parts: usize,
}

//! Describes a solid as a whole, in numbers: see [`Shape`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most pieces, and the most spaces, that a [`Shape`] lists. It lists the largest ones.
pub const PIECES_TOLD: usize = 8;

/// The number of cross sections in a [`Shape`].
pub const LEVELS: u32 = 8;

/// A description of the solid as a whole, with y up: whether it is in one piece, whether it has
/// closed spaces inside, what it rests on, and how it changes from bottom to top. Lengths are in
/// model units, accurate to about a voxel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Shape {
    /// The number of separate pieces, or 0 if there is no solid. More than one means that a part
    /// floats, or that specks are left over. Pieces of fewer than eight voxels are not counted.
    pub piece_count: usize,
    /// The eight largest pieces, largest first.
    pub pieces: Vec<Piece>,
    /// The number of spaces inside the solid with no way out, where resin or powder would be
    /// trapped. It is 0 once every hollow has a hole. Spaces of fewer than eight voxels are not
    /// counted, and a hole thinner than a voxel or two may count as closed.
    #[serde(default)]
    pub space_count: usize,
    /// The eight largest of those spaces, largest first.
    #[serde(default)]
    pub spaces: Vec<Piece>,
    /// The centre of mass of the largest piece.
    pub center_of_mass: Option<[f64; 3]>,
    /// The rectangle around every part of the largest piece that is within two voxels of its
    /// lowest point.
    pub base: Option<Base>,
    /// Eight horizontal cuts, spread evenly from bottom to top.
    pub levels: Vec<Level>,
}

/// One piece of a solid, or one space inside it, given by its volume and the box around it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Piece {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub volume: f64,
}

/// The area that a solid rests on, given by the corners of a rectangle along x and z.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Base {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

/// A horizontal cut through the solid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Level {
    /// The height of the cut.
    pub y: f64,
    /// The corners of the rectangle around the cut, as x and z.
    pub min: [f64; 2],
    pub max: [f64; 2],
    /// The number of separate parts in the cut. A cut through a body with an arm on each side
    /// has three.
    pub parts: usize,
}

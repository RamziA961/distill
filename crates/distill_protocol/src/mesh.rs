//! What is wrong with a mesh, in numbers.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How sound a mesh is, as counts of each kind of problem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MeshReport {
    /// Whether it is clear everywhere what is inside the solid, so that a slicer can use the mesh as
    /// it is. This is so if there are no `open_edges`, `crowded_edges`, `turned_edges` and
    /// `crossings`.
    pub solid: bool,
    pub triangles: usize,
    /// The number of separate parts. Several are not a problem in themselves.
    pub parts: usize,
    /// Edges with only one triangle, which are those around holes.
    pub open_edges: usize,
    /// Edges with more than two triangles.
    pub crowded_edges: usize,
    /// Edges between two triangles of which one faces inwards.
    pub turned_edges: usize,
    /// Pairs of triangles that cut through each other. CAD programs can refuse a mesh that has any.
    pub crossings: usize,
    /// Places where the surface goes back over itself, like paper with a crease. Most are too small
    /// to see, and nearly every mesh with sharp edges has some. A CAD program may refuse them.
    pub folds: usize,
    /// Triangles that are far longer than they are high. They are harmless in most programs.
    pub slivers: usize,
}

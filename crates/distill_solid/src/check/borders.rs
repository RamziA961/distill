//! Looks for edges of a face that cross each other.
//!
//! Each edge can be right by itself, and run a little past the point where another one cuts it off.
//! CAD programs do not accept such a face.

use glam::DVec3;

use super::cells::Cells;
use crate::{
    path::distance_to_piece,
    solid::{DETAIL, Solid},
};

/// The edges of a face as straight lines. Each is as short as the smallest detail, or shorter.
pub(super) fn pieces(solid: &Solid, face: usize) -> Vec<[DVec3; 2]> {
    (solid.faces[face].borders.iter().flatten())
        .flat_map(|stretch| {
            let curve = &solid.edges[stretch.edge].curve;
            let count = (curve.length() / (DETAIL * solid.net.voxel))
                .ceil()
                .max(1.0);
            curve.pieces(count as u32)
        })
        .collect()
}

/// A place where two of the `pieces` of a face cross, if there is one. The tip of a cone also counts
/// as crossing an edge if it is too close to it.
pub(super) fn crossing(solid: &Solid, face: usize, pieces: &[[DVec3; 2]]) -> Option<DVec3> {
    let detail = DETAIL * solid.net.voxel;
    let is_near_edge =
        |tip: &DVec3| (pieces.iter()).any(|piece| distance_to_piece(*piece, *tip) < detail);
    if let Some(tip) = solid.tip(face).filter(is_near_edge) {
        return Some(tip);
    }
    let surface = &solid.faces[face].surface;
    let middle = |[from, to]: [DVec3; 2]| 0.5 * (from + to);
    let mut cells = Cells::new(detail);
    for (number, piece) in pieces.iter().enumerate() {
        let normal = surface.normal(middle(*piece));
        let mut others = cells.near(middle(*piece));
        if others.any(|other: usize| do_cross(*piece, pieces[other], normal, solid.exact())) {
            return Some(middle(*piece));
        }
        drop(others);
        cells.add(middle(*piece), number);
    }
    None
}

/// Whether two straight lines cross, as seen along `normal`. Lines that start or end at the same
/// point do not.
fn do_cross(one: [DVec3; 2], other: [DVec3; 2], normal: DVec3, exact: f64) -> bool {
    let do_touch = one
        .iter()
        .any(|a| other.iter().any(|b| a.distance(*b) <= exact));
    let separates = |[from, to]: [DVec3; 2], points: [DVec3; 2]| {
        let [a, b] = points.map(|point| (to - from).cross(point - from).dot(normal));
        a * b < 0.0
    };
    !do_touch && separates(one, other) && separates(other, one)
}

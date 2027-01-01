//! Compares a solid with the model that it was built from.
//!
//! A solid can be whole and have about the right volume, and still be wrong: a groove in the middle
//! of a flat side can be missing, for example. So after looking at the solid itself, this asks the
//! model:
//!
//! 1. [`borders`] looks for edges that cross each other.
//! 2. [`faces`] asks whether the model ends at every face and every edge of the solid.
//! 3. [`missing`] looks through all of the space for a surface that no face belongs to.

mod borders;
mod cells;
mod faces;
mod missing;

#[cfg(test)]
mod tests;

use distill_core::{Aabb, Distances};
use glam::DVec3;

use crate::{
    problem::Problem,
    solid::{DETAIL, Solid},
};

/// How far the model can be from a face, in voxels.
const CLOSE: f64 = 0.01;

/// How many distances are asked for in one go. The check can be cancelled in between.
const AT_ONCE: usize = 1 << 18;

/// A [`Solid`] that was compared with its model.
#[derive(Debug)]
pub struct Checked {
    solid: Solid,
    /// A detail that is narrower than this can have been missed, in model units.
    pub detail: f64,
}

impl Checked {
    pub(crate) fn solid(&self) -> &Solid {
        &self.solid
    }
}

/// Checks that `solid` is the same as `surface` everywhere within `bounds`. If it is not, this gives
/// places where it is not. There can be more of them than it says.
///
/// The distances may be too small, but not too large. Otherwise a small part that is missing can go
/// unseen.
///
/// # Errors
///
/// If `surface` cannot give a distance.
pub async fn check<S: Distances>(
    solid: Solid,
    bounds: &Aabb,
    surface: &mut S,
) -> Result<Result<Checked, Vec<Problem>>, S::Error> {
    if let Some(hole) = solid.hole() {
        return Ok(Err(vec![Problem::Edge(hole)]));
    }
    let pieces: Vec<Vec<[DVec3; 2]>> = (0..solid.faces.len())
        .map(|face| borders::pieces(&solid, face))
        .collect();
    let crossings: Vec<Problem> = (pieces.iter().enumerate())
        .filter_map(|(face, pieces)| borders::crossing(&solid, face, pieces))
        .map(Problem::Crossing)
        .collect();
    if !crossings.is_empty() {
        return Ok(Err(crossings));
    }
    let wrong = faces::wrong(&solid, &pieces, surface).await?;
    if !wrong.is_empty() {
        return Ok(Err(wrong));
    }
    let missing = missing::surfaces(&solid, &pieces, bounds, surface).await?;
    if !missing.is_empty() {
        return Ok(Err(missing));
    }
    let detail = DETAIL * solid.net.voxel;
    Ok(Ok(Checked { solid, detail }))
}

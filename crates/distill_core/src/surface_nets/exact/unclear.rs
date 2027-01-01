//! Asks the surface itself where the solid goes on between two cells, and where there is a gap.
//!
//! The grid cannot tell if the solid corners of a side lie across from each other. That happens where
//! two parts nearly touch, and also along a thin, sharp rim. Leaving a gap in a rim would make a small
//! tunnel through it. One distance, in the middle of the side, gives the right answer nearly always. A
//! guess from the distances at the corners, such as the asymptotic decider, is often wrong near sharp
//! edges, because the distance does not change evenly there.

use glam::Vec3;

use crate::{
    Distances, SdfGrid,
    distances::Probe,
    surface_nets::{
        CrossedCell,
        joined::JoinedSides,
        sheets::{unclear_sides, upper_side},
    },
};

/// The unclear sides of the `crossed` cells of `grid` that have solid in the middle.
pub(super) async fn sides_with_solid<S: Distances>(
    grid: &SdfGrid,
    crossed: &[CrossedCell],
    probe: &mut Probe<'_, S>,
) -> Result<JoinedSides, S::Error> {
    // Two cells share a side, so each cell only looks at the far one along each axis.
    let sides: Vec<_> = (crossed.iter())
        .flat_map(|&(cell, solid)| {
            let unclear = unclear_sides(solid);
            (0..3)
                .filter(move |axis| unclear >> upper_side(*axis) & 1 == 1)
                .map(move |axis| (cell, axis))
        })
        .collect();
    let middles: Vec<Vec3> = (sides.iter())
        .map(|&(cell, axis)| {
            let from_cell = 0.5 * (Vec3::ONE + Vec3::AXES[axis]);
            grid.voxel_center(cell) + grid.voxel_size * from_cell
        })
        .collect();
    let distances = probe.distances(&middles).await?;
    let mut joined = JoinedSides::default();
    for (&(cell, axis), distance) in sides.iter().zip(distances) {
        if distance < 0.0 {
            joined.switch(cell, axis);
        }
    }
    Ok(joined)
}

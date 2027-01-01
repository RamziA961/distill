//! Remembers the sides of cells where the surface joins the solid instead of leaving a gap.
//!
//! Where the solid corners of a side lie across from each other, two lines of the surface run over
//! that side. They usually go around the solid corners, which leaves a gap between those. If the solid
//! goes on there, they have to go around the two corners in the air instead. The grid cannot tell, but
//! an exact mesh can ask.
//!
//! Some sides have to change so that every edge of the mesh has two triangles. If both lines belong to
//! one sheet in the cell on each side, they would join the same two vertices, and four triangles would
//! meet at one edge. A sheet leaves its cell along a closed loop of lines. Connecting the ends of two
//! of its lines the other way cuts the loop in two, so each line gets a sheet and a vertex of its own,
//! in both cells. This is done for one side after another: a second change could connect two loops
//! again, if the first has already cut the sheet.
//!
//! This comes before what the model says. Where the solid is only one voxel wide at such a side, it is
//! parted there, even if the model joins it.

use glam::UVec3;
use rustc_hash::FxHashMap;

use super::{
    CrossedCell,
    sheets::{edges_of_sheets, edges_of_side, lower_side, upper_side},
};

/// The sides where the lines go around the air. For each cell that has any, there is a bit for each of
/// its sides, as in [`edges_of_sheets`]. Nearly all cells have none.
#[derive(Default)]
pub(super) struct JoinedSides(FxHashMap<UVec3, u8>);

impl JoinedSides {
    /// The sides of `cell` that are joined.
    pub(super) fn of(&self, cell: UVec3) -> u8 {
        self.0.get(&cell).copied().unwrap_or(0)
    }

    /// Joins the side between `cell` and the next one along `axis`, or leaves a gap there if it was
    /// joined. Both cells then have the same lines on it.
    pub(super) fn switch(&mut self, cell: UVec3, axis: usize) {
        *self.0.entry(cell).or_default() ^= 1 << upper_side(axis);
        *self.0.entry(next_along(cell, axis)).or_default() ^= 1 << lower_side(axis);
    }

    /// Switches the sides where four triangles would meet at one edge, and gives back all sides that
    /// are joined then. `crossed` are all cells that the surface passes through.
    pub(super) fn without_crowded_edges(mut self, crossed: &[CrossedCell]) -> Self {
        // There are only so many ways for the corners to be solid, so each is worked out once.
        let usually_crowded: Vec<bool> = (0..=u8::MAX).map(|solid| is_crowded(solid, 0)).collect();
        // Switching a side only ever cuts sheets, so no other cell can become crowded later.
        let mut cells: Vec<CrossedCell> = (crossed.iter().copied())
            .filter(|&(cell, solid)| match self.of(cell) {
                0 => usually_crowded[usize::from(solid)],
                joined => is_crowded(solid, joined),
            })
            .collect();
        // The same surface gives the same mesh, in whichever order its cells were found.
        cells.sort_unstable_by_key(|(cell, _)| cell.to_array());
        let solid: FxHashMap<UVec3, u8> = cells.iter().copied().collect();

        for (cell, corners) in cells {
            for axis in 0..3 {
                let next = next_along(cell, axis);
                let Some(&next_corners) = solid.get(&next) else {
                    continue;
                };
                if is_crossed_twice(corners, self.of(cell), upper_side(axis))
                    && is_crossed_twice(next_corners, self.of(next), lower_side(axis))
                {
                    self.switch(cell, axis);
                }
            }
        }
        self
    }
}

/// The cell after `cell` along `axis`.
fn next_along(mut cell: UVec3, axis: usize) -> UVec3 {
    cell[axis] += 1;
    cell
}

/// Whether one sheet has both lines on any side of a cell.
fn is_crowded(solid: u8, joined: u8) -> bool {
    (0..6).any(|side| is_crossed_twice(solid, joined, side))
}

/// Whether one sheet has both lines on this side of a cell, and so crosses all four of its edges.
fn is_crossed_twice(solid: u8, joined: u8, side: usize) -> bool {
    let all = edges_of_side(side);
    (edges_of_sheets(solid, joined).iter()).any(|sheet| sheet & all == all)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whichever corners are solid and whichever sides were joined before, switching a side where one
    /// sheet has both lines gives each line a sheet of its own. No other sheet changes.
    #[test]
    fn switching_a_side_cuts_its_sheet_in_two() {
        let mut cut = 0;
        for (solid, joined) in (0..=u8::MAX).flat_map(|s| (0..1 << 6).map(move |j| (s, j))) {
            for side in (0..6).filter(|&side| is_crossed_twice(solid, joined, side)) {
                let before = edges_of_sheets(solid, joined);
                let after = edges_of_sheets(solid, joined ^ 1 << side);
                assert_eq!(after.len(), before.len() + 1, "{solid:08b} {joined:06b}");
                assert!(!is_crossed_twice(solid, joined ^ 1 << side, side));
                assert!(after.iter().all(|sheet| sheet.count_ones() >= 3));
                let kept = before.iter().filter(|sheet| after.contains(sheet));
                assert_eq!(kept.count(), before.len() - 1);
                cut += 1;
            }
        }
        assert!(cut > 0, "no sheet has two lines on a side");
    }
}

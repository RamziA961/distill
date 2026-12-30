//! Finds the sides of cells where the surface has to join the solid, so that every edge of the mesh
//! has two triangles.
//!
//! Where the solid corners of a side lie across from each other, two lines of the surface run over
//! that side. They usually go around the solid corners. If both lines belong to one sheet in the cell
//! on each side, they would join the same two vertices, and four triangles would meet at one edge.
//!
//! The lines then go around the two corners in the air instead. A sheet leaves its cell along a closed
//! loop of lines. Connecting the ends of two of its lines the other way cuts the loop in two, so each
//! line gets a sheet and a vertex of its own, in both cells. This is done for one side after another:
//! a second change could connect two loops again, if the first has already cut the sheet.

use glam::UVec3;
use rustc_hash::FxHashMap;

use super::sheets::{edges_of_sheets, edges_of_side};

/// The sides of some cells where the lines go around the air, as in [`edges_of_sheets`]. A cell that
/// is not in here has none, which is so for nearly all of them.
///
/// `crossed` are the cells that the surface passes through, each with a bit for every solid corner.
pub(super) fn joined_sides(crossed: &[(UVec3, u8)]) -> FxHashMap<UVec3, u8> {
    // There are only so many ways for the corners to be solid, so each is worked out once.
    let may_join: Vec<bool> = (0..=u8::MAX)
        .map(|solid| (0..6).any(|side| is_crossed_twice(solid, 0, side)))
        .collect();
    let mut cells: Vec<(UVec3, u8)> = (crossed.iter().copied())
        .filter(|&(_, solid)| may_join[usize::from(solid)])
        .collect();
    // The same surface gives the same mesh, in whichever order its cells were found.
    cells.sort_unstable_by_key(|(cell, _)| cell.to_array());
    let solid: FxHashMap<UVec3, u8> = cells.iter().copied().collect();

    let mut joined = FxHashMap::<UVec3, u8>::default();
    for (cell, corners) in cells {
        for axis in 0..3 {
            let mut next = cell;
            next[axis] += 1;
            let Some(&next_corners) = solid.get(&next) else {
                continue;
            };
            let [here, there] = [cell, next].map(|cell| joined.get(&cell).copied().unwrap_or(0));
            let (last, first) = (2 * axis + 1, 2 * axis);
            if is_crossed_twice(corners, here, last) && is_crossed_twice(next_corners, there, first)
            {
                joined.insert(cell, here | 1 << last);
                joined.insert(next, there | 1 << first);
            }
        }
    }
    joined
}

/// Whether one sheet has both lines on this side of a cell, and so crosses all four of its edges.
fn is_crossed_twice(solid: u8, joined: u8, side: usize) -> bool {
    let all = edges_of_side(side);
    (edges_of_sheets(solid, joined).iter()).any(|sheet| sheet & all == all)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whichever corners are solid and whichever sides were joined before, joining a side where one
    /// sheet has both lines gives each line a sheet of its own. No other sheet changes.
    #[test]
    fn joining_a_side_cuts_its_sheet_in_two() {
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

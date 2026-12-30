//! Finds the sheets of the surface in a cell: the pieces of it there that are not connected within
//! the cell.
//!
//! Most cells have one sheet. Two can share a cell where parts of a model nearly touch, or where a
//! wall is thinner than a voxel. Each then needs a vertex of its own: with one between them, the
//! sheets would be pulled together there.
//!
//! The surface leaves a cell through its sides, so the edges that it crosses are followed from side
//! to side. A side with two crossed edges has one line of the surface between them. A side with
//! four has two lines, and its solid corners are across from each other. The lines are then taken
//! to go around the solid corners, which keeps two parts of a model apart rather than joining them.
//! The cell on the other side sees the same corners and does the same, so the sheets always meet.

use glam::UVec3;

/// The 12 edges of a cell, as pairs of corner numbers. In a corner's number, bit 0 is +x, bit 1
/// is +y and bit 2 is +z. [`edge_from`] relies on the order.
pub(super) const CELL_EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

/// One connected piece of the surface within one cell. A cell can have several, where parts of a
/// model nearly touch. Each has a vertex of its own in the mesh.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sheet {
    /// The cell, by its lowest voxel.
    pub(super) cell: UVec3,
    /// A bit for each edge of the cell, set if this sheet crosses it. The four edges along x come
    /// first, then those along y and z. Each four are in the order of the corners they start from,
    /// where x counts first and z last.
    pub(super) edges: u16,
    /// The same for the edges that the cell's other sheets cross. An edge that is in neither can
    /// still be crossed by the exact surface, where the grid is too coarse to show it.
    pub(super) others: u16,
}

impl Sheet {
    /// The voxel at this corner of the cell.
    pub(super) fn corner(&self, i: usize) -> UVec3 {
        let i = i as u32;
        self.cell + UVec3::new(i & 1, i >> 1 & 1, i >> 2 & 1)
    }

    /// Whether the sheet crosses this edge, a position in [`CELL_EDGES`].
    pub(super) fn crosses(&self, edge: usize) -> bool {
        self.edges >> edge & 1 == 1
    }

    /// Whether another sheet in the same cell crosses this edge.
    pub(super) fn is_of_other(&self, edge: usize) -> bool {
        self.others >> edge & 1 == 1
    }
}

/// The position in [`CELL_EDGES`] of the edge that starts at corner `start` and runs along `axis`.
pub(super) fn edge_from(start: usize, axis: usize) -> usize {
    // The edge starts where the bit of `axis` is 0. The other two bits number the four edges.
    let below = start & ((1 << axis) - 1);
    let above = start >> (axis + 1) << axis;
    4 * axis + (above | below)
}

/// The edges that each sheet in a cell crosses, as in [`Sheet::edges`]. `solid` has a bit for each
/// corner of the cell, set if that corner is in the solid.
pub(super) fn edges_of_sheets(solid: u8) -> Vec<u16> {
    let is_solid = |corner: usize| solid >> corner & 1 == 1;
    let is_crossed = |edge: usize| {
        let (a, b) = CELL_EDGES[edge];
        is_solid(a) != is_solid(b)
    };
    let solid_end = |edge: usize| {
        let (a, b) = CELL_EDGES[edge];
        if is_solid(a) { a } else { b }
    };

    // The sheet of each edge. At first, each crossed edge has one to itself.
    let mut sheets: [u16; 12] = std::array::from_fn(|edge| u16::from(is_crossed(edge)) << edge);
    for (axis, end) in (0..3).flat_map(|axis| [(axis, 0), (axis, 1)]) {
        let is_on_side = |corner: usize| corner >> axis & 1 == end;
        let crossed: Vec<usize> = (0..12)
            .filter(|&edge| {
                let (a, b) = CELL_EDGES[edge];
                is_crossed(edge) && is_on_side(a) && is_on_side(b)
            })
            .collect();
        for (i, &one) in crossed.iter().enumerate() {
            for &other in &crossed[i + 1..] {
                if crossed.len() == 2 || solid_end(one) == solid_end(other) {
                    let joined = sheets[one] | sheets[other];
                    for sheet in sheets.iter_mut().filter(|sheet| **sheet & joined != 0) {
                        *sheet = joined;
                    }
                }
            }
        }
    }
    // Every edge of a sheet now has the whole sheet, so take it from the first one.
    (0..12)
        .filter(|&edge| sheets[edge].trailing_zeros() == edge as u32)
        .map(|edge| sheets[edge])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_are_found_by_where_they_start() {
        for (edge, (start, end)) in CELL_EDGES.into_iter().enumerate() {
            let axis = (end - start).trailing_zeros() as usize;
            assert_eq!(edge_from(start, axis), edge);
        }
    }

    #[test]
    fn corners_across_from_each_other_have_a_sheet_each() {
        let sheets = |corners: &[u8]| {
            let solid = corners.iter().fold(0, |bits, corner| bits | 1 << corner);
            edges_of_sheets(solid).len()
        };
        assert_eq!(sheets(&[0]), 1);
        assert_eq!(sheets(&[0, 1]), 1, "they share an edge");
        assert_eq!(sheets(&[0, 3]), 2, "they are across a side");
        assert_eq!(sheets(&[0, 7]), 2, "they are across the cell");
        assert_eq!(sheets(&[0, 3, 5, 6]), 4);
        assert_eq!(sheets(&[1, 2, 3, 4, 5, 6]), 2, "the air is in two corners");
    }

    /// Whichever corners are solid, each crossed edge belongs to one sheet, and each sheet goes
    /// all the way around, which takes three edges or more.
    #[test]
    fn every_crossed_edge_has_one_sheet() {
        for solid in 0..=u8::MAX {
            let crossed = (0..12).filter(|&edge| {
                let (a, b) = CELL_EDGES[edge];
                solid >> a & 1 != solid >> b & 1
            });
            let crossed = crossed.fold(0u16, |bits, edge| bits | 1 << edge);
            let sheets = edges_of_sheets(solid);
            assert_eq!(sheets.iter().fold(0, |all, sheet| all | sheet), crossed);
            let count: u32 = sheets.iter().map(|sheet| sheet.count_ones()).sum();
            assert_eq!(
                count,
                crossed.count_ones(),
                "{solid:08b}: an edge is in two sheets"
            );
            assert!(
                sheets.iter().all(|sheet| sheet.count_ones() >= 3),
                "{solid:08b}"
            );
        }
    }
}

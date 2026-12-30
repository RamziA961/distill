//! Looks up a number for each cell along a surface, without storing the rest of the grid.

use glam::UVec3;

/// The number of cells along each side of a block of a [`CellMap`].
const BLOCK: u32 = 8;

/// Marks a missing block or a cell without a number.
const NONE: u32 = u32::MAX;

/// A number for some of the cells of a grid, looked up by the cell's lowest voxel. The numbers are
/// stored in blocks of cells, and only blocks with a number are stored, so this stays small if the
/// cells are those along a surface.
pub(super) struct CellMap {
    /// The number of blocks along each axis.
    size: UVec3,
    /// The position of each block in `blocks`, or [`NONE`].
    table: Vec<u32>,
    blocks: Vec<[u32; BLOCK.pow(3) as usize]>,
}

impl CellMap {
    /// A map without numbers, for a grid with this many voxels along each axis.
    pub(super) fn new(resolution: UVec3) -> Self {
        let size = (resolution + BLOCK - 1) / BLOCK;
        Self {
            size,
            table: vec![NONE; size.element_product() as usize],
            blocks: Vec::new(),
        }
    }

    /// The position of `cell`'s block in the table, and of `cell` within that block.
    fn place(&self, cell: UVec3) -> (usize, usize) {
        let linear = |index: UVec3, size: UVec3| {
            (index.x + index.y * size.x + index.z * size.x * size.y) as usize
        };
        (
            linear(cell / BLOCK, self.size),
            linear(cell % BLOCK, UVec3::splat(BLOCK)),
        )
    }

    pub(super) fn insert(&mut self, cell: UVec3, number: u32) {
        let (block, local) = self.place(cell);
        if self.table[block] == NONE {
            self.table[block] = self.blocks.len() as u32;
            self.blocks.push([NONE; BLOCK.pow(3) as usize]);
        }
        self.blocks[self.table[block] as usize][local] = number;
    }

    pub(super) fn get(&self, cell: UVec3) -> Option<u32> {
        let (block, local) = self.place(cell);
        let block = self.blocks.get(self.table[block] as usize)?;
        Some(block[local]).filter(|&number| number != NONE)
    }
}

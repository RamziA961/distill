//! A field that is stored finely only near its surface. A coarse grid holds the field
//! everywhere, and bricks of fine voxels hold it where the surface passes through or comes near.
//!
//! # Which cells get a brick
//!
//! The fine grid is cut into cells of [`BRICK`]³ voxels. A cell gets a brick in either of these
//! cases, looking at its own values and those one voxel past it:
//!
//! - The values change sign.
//! - One of the values is within [`BAND_VOXELS`] voxels of the surface. How far a value is from
//!   the surface is judged by how steep the field is around that cell, not by the steepness of
//!   the whole field. A steep field therefore keeps as many voxels around its surface as a true
//!   distance does.
//!
//! A brick holds (`BRICK` + 1)³ values: the cell's own voxels, and the first layer of the cells
//! after it. Those cells hold that layer too, but with a copy here, sampling anywhere in a cell
//! needs only its own brick. The coarse grid holds the field at the corners of the cells.
//!
//! # How the answers compare to a dense field's
//!
//! Read through [`Field`], a sparse field gives the same answers as the dense field it was made
//! from wherever a brick holds the voxels that are read. That covers the band around the
//! surface, and so the surface itself and its normals. It is certain for a field no steeper than
//! a distance; for a steeper one, it depends on the steepness measured around each cell.
//!
//! Elsewhere, values are interpolated from the corners of the cell. Those corners are all at
//! least a band's width from the surface, on the same side. The result therefore always has the
//! dense field's sign, and is never closer to the surface than the band. The solid's surface,
//! volume and extent, and the points where rays cross it, are the same as the dense field's.
//!
//! This only holds if the bricks are where the rules above put them. A field made from parts
//! ([`SparseField::from_parts`]), as the GPU does, may lack bricks where the surface is, for
//! example after a step that ran out of them. There it has the coarse grid's sign, and the
//! surface can be lost.

use glam::{IVec3, UVec3};

use crate::{
    field::{Field, filled},
    grid::SdfGrid,
};

/// How many voxels a cell has along each side.
pub const BRICK: u32 = 8;

/// The number of values a brick holds along each side: its own cell's, and the first layer of
/// the next cell.
const SIDE: u32 = BRICK + 1;

/// How close to the surface a value must be, in voxels, for its cell to get a brick. This is
/// more than the distance to the farthest voxel that is read for a normal at the surface. A
/// normal uses central differences one voxel each way, interpolated between voxels, which reads
/// voxels at most √6 voxels from the surface.
pub const BAND_VOXELS: f32 = 3.0;

/// How many voxels past a cell are also used to judge how steep the field is there. This covers
/// the field between a crossing just outside the cell and the voxels inside it that a normal
/// reads.
const REACH: u32 = 1;

/// Marks a cell without a brick in the table.
const EMPTY: u32 = u32::MAX;

/// A field on the CPU that only has a value for every voxel near its surface, which saves a lot of
/// memory.
///
/// This is how a field arrives from the GPU. To ask it something, read it through
/// [`Field::sparse`].
///
/// The grid is cut into cells of 8 × 8 × 8 voxels. A cell near the surface has a *brick*, with the
/// value of each of its voxels. The others only have a value at each corner, and those in between
/// are worked out from these. What is near the surface is therefore exact, and what is far away is
/// not.
///
/// # How the answers compare to those of a full field
///
/// The surface, the volume, the extent and the points where rays hit are the same as if every voxel
/// had a value. Away from the surface, a value is only an estimate, but it always has the right
/// sign, and is never nearer to the surface than [`BAND_VOXELS`].
///
/// This only holds if every cell near the surface has a brick. A step on the GPU can run out of
/// room for bricks. The surface can then be lost where one is missing.
#[derive(Clone, Debug)]
pub struct SparseField {
    grid: SdfGrid,
    /// The number of cells along each axis: the fine resolution divided by [`BRICK`], rounded
    /// up.
    cells: UVec3,
    /// The field at the corners of the cells. There are `cells + 1` corners along each axis,
    /// with x changing fastest.
    coarse: Vec<f32>,
    /// The position of each cell's brick in `bricks`, or [`EMPTY`].
    table: Vec<u32>,
    /// The bricks, with [`SIDE`]³ values each, x changing fastest.
    bricks: Vec<f32>,
    /// Whether the surface may reach a cell without a brick: see [`Self::leaked`].
    leaked: bool,
}

impl SparseField {
    /// Makes a sparse field from `field`.
    pub fn from_dense(field: &Field) -> Self {
        let grid = field.grid;
        let last = grid.resolution - 1;
        let cells = (grid.resolution + BRICK - 1) / BRICK;
        let mut sparse = Self {
            grid,
            cells,
            coarse: Vec::with_capacity((cells + 1).element_product() as usize),
            table: Vec::with_capacity(cells.element_product() as usize),
            bricks: Vec::new(),
            leaked: false,
        };
        let mut values = Vec::with_capacity(SIDE.pow(3) as usize);
        let mut around = Vec::with_capacity(WINDOW.pow(3) as usize);
        for cell in box_indices(cells) {
            let origin = cell * BRICK;
            // Past the grid's faces, use the nearest voxel's value, as sampling does.
            let voxel = |local: UVec3| {
                let index = (origin + local).as_ivec3() - REACH as i32;
                field.at(index.clamp(IVec3::ZERO, last.as_ivec3()).as_uvec3())
            };
            around.clear();
            around.extend(box_indices(UVec3::splat(WINDOW)).map(voxel));
            let slot = if near_surface(&around, grid.voxel_size) {
                values.clear();
                values.extend(box_indices(UVec3::splat(SIDE)).map(|local| voxel(local + REACH)));
                let slot = u32::try_from(sparse.brick_count()).expect("fewer bricks than cells");
                sparse.bricks.extend_from_slice(&values);
                slot
            } else {
                EMPTY
            };
            sparse.table.push(slot);
        }
        sparse.coarse = box_indices(cells + 1)
            .map(|corner| field.at(corner_voxel(corner, last)))
            .collect();
        sparse
    }

    /// Makes the sparse field on `grid` from its parts, which is how the GPU stores one:
    ///
    /// - `coarse` is the field at the corners of the cells, `cells + 1` along each axis, x
    ///   changing fastest.
    /// - `table` has each cell's brick, or `u32::MAX`.
    /// - `bricks` has (`BRICK` + 1)³ values for each brick, x changing fastest.
    ///
    /// The result is `None` if the parts do not fit the grid or each other.
    pub fn from_parts(
        grid: SdfGrid,
        coarse: Vec<f32>,
        table: Vec<u32>,
        bricks: Vec<f32>,
    ) -> Option<Self> {
        let cells = (grid.resolution + BRICK - 1) / BRICK;
        let brick_values = SIDE.pow(3) as usize;
        let brick_count = bricks.len() / brick_values;
        let fits = coarse.len() == (cells + 1).element_product() as usize
            && table.len() == cells.element_product() as usize
            && bricks.len().is_multiple_of(brick_values)
            && table
                .iter()
                .all(|&slot| slot == EMPTY || (slot as usize) < brick_count);
        fits.then_some(Self {
            grid,
            cells,
            coarse,
            table,
            bricks,
            leaked: false,
        })
    }

    /// Sets whether the field's surface is known to reach cells without a brick. This can happen
    /// to the output of a step that is steeper than its corners show, if repeated runs did not
    /// fix it. Cells without a brick are then read voxel by voxel, instead of being treated as
    /// wholly on one side.
    pub fn leaked(self, leaked: bool) -> Self {
        Self { leaked, ..self }
    }

    /// Whether, for every cell without a brick, all the values its brick would hold have the
    /// same sign. This is true unless the field [`Self::leaked`].
    pub(crate) fn one_sign_without_bricks(&self) -> bool {
        !self.leaked
    }

    /// Where the voxels are.
    pub fn grid(&self) -> SdfGrid {
        self.grid
    }

    /// The field at the corners of the cells: see [`Self::from_parts`].
    pub fn coarse(&self) -> &[f32] {
        &self.coarse
    }

    /// Each cell's brick, or `u32::MAX`: see [`Self::from_parts`].
    pub fn table(&self) -> &[u32] {
        &self.table
    }

    /// The values of the bricks: see [`Self::from_parts`].
    pub fn bricks(&self) -> &[f32] {
        &self.bricks
    }

    /// The number of cells, with or without a brick.
    pub fn cell_count(&self) -> usize {
        self.table.len()
    }

    /// The number of cells that have a brick.
    pub fn brick_count(&self) -> usize {
        self.bricks.len() / SIDE.pow(3) as usize
    }

    fn cell_index(&self, cell: UVec3) -> usize {
        (cell.x + cell.y * self.cells.x + cell.z * self.cells.x * self.cells.y) as usize
    }

    /// The number of cells along each axis.
    #[cfg(test)]
    pub(crate) fn cells(&self) -> UVec3 {
        self.cells
    }

    /// Whether `cell` has a brick.
    pub(crate) fn has_brick(&self, cell: UVec3) -> bool {
        self.table[self.cell_index(cell)] != EMPTY
    }

    /// Whether `cell`, which must have no brick, is inside the solid. All of its values are at
    /// least a band's width from the surface, on the same side.
    pub(crate) fn far_inside(&self, cell: UVec3) -> bool {
        self.far(cell * BRICK, cell) < 0.0
    }

    /// Whether the voxels from `low` to `high` are all inside the solid (`true`) or all outside
    /// (`false`), judged by their cells alone. The result is `None` if any of those cells has a
    /// brick, or if they are not all on the same side. This must not be used on a field that
    /// [`Self::leaked`].
    pub(crate) fn side_between(&self, low: UVec3, high: UVec3) -> Option<bool> {
        let (low, high) = (low / BRICK, high / BRICK);
        let mut side = None;
        for z in low.z..=high.z {
            for y in low.y..=high.y {
                for x in low.x..=high.x {
                    let cell = UVec3::new(x, y, z);
                    if self.has_brick(cell) {
                        return None;
                    }
                    let corners = self.cells + 1;
                    let corner = x + y * corners.x + z * corners.x * corners.y;
                    let inside = self.coarse[corner as usize] < 0.0;
                    if side.is_some_and(|side| side != inside) {
                        return None;
                    }
                    side = Some(inside);
                }
            }
        }
        side
    }

    /// The cells that have bricks, by their position along each axis.
    pub(crate) fn brick_cells(&self) -> impl Iterator<Item = UVec3> + '_ {
        box_indices(self.cells).filter(|&cell| self.table[self.cell_index(cell)] != EMPTY)
    }

    /// The value at `local` in the brick of `cell`, if the cell has one.
    fn in_brick(&self, cell: UVec3, local: UVec3) -> Option<f32> {
        let slot = self.table[self.cell_index(cell)];
        (slot != EMPTY).then(|| {
            let offset = local.x + local.y * SIDE + local.z * SIDE * SIDE;
            self.bricks[slot as usize * SIDE.pow(3) as usize + offset as usize]
        })
    }

    /// The field at the centre of voxel `index`. It comes from a brick if one holds the voxel,
    /// and otherwise from the coarse grid. The brick may be that of the voxel's own cell or, for
    /// a voxel on the cell's low faces, that of a cell before it, which holds the voxel too.
    pub(crate) fn at(&self, index: UVec3) -> f32 {
        let (cell, local) = (index / BRICK, index % BRICK);
        if let Some(value) = self.in_brick(cell, local) {
            return value;
        }
        // Along each axis, try the cell itself, then the one before it if that holds the voxel
        // too.
        let back = local.cmpeq(UVec3::ZERO) & cell.cmpgt(UVec3::ZERO);
        if back.any() {
            for corner in 1..8u32 {
                let step = UVec3::new(corner & 1, (corner >> 1) & 1, (corner >> 2) & 1);
                let wanted = step.cmpeq(UVec3::ONE);
                if (wanted & !back).any() {
                    continue;
                }
                if let Some(value) = self.in_brick(cell - step, local + step * BRICK) {
                    return value;
                }
            }
        }
        self.far(index, cell)
    }

    /// The field at voxel `index` and at the seven voxels after it along the axes. In each one's
    /// position in the array, bit 0 stands for +x, bit 1 for +y and bit 2 for +z.
    pub(crate) fn cube(&self, index: UVec3) -> [f32; 8] {
        let (cell, local) = (index / BRICK, index % BRICK);
        let slot = self.table[self.cell_index(cell)];
        let step = |i: usize| UVec3::new(i as u32 & 1, (i as u32 >> 1) & 1, (i as u32 >> 2) & 1);
        if slot == EMPTY {
            return std::array::from_fn(|i| self.at(index + step(i)));
        }
        // The brick has all eight, as it also holds the first layer of the cells after it.
        let brick = &self.bricks[slot as usize * SIDE.pow(3) as usize..][..SIDE.pow(3) as usize];
        std::array::from_fn(|i| {
            let at = local + step(i);
            brick[(at.x + at.y * SIDE + at.z * SIDE * SIDE) as usize]
        })
    }

    /// The field at voxel `index`, which lies in `cell`, a cell without a brick, interpolated
    /// from the cell's corners. All of the cell's values are at least a band's width from the
    /// surface, on the same side. That includes the corners, and so everything interpolated
    /// between them.
    fn far(&self, index: UVec3, cell: UVec3) -> f32 {
        let last = self.grid.resolution - 1;
        let low = corner_voxel(cell, last);
        let high = corner_voxel(cell + 1, last);
        let span = (high - low).max(UVec3::ONE).as_vec3();
        let t = ((index - low).as_vec3() / span).clamp(glam::Vec3::ZERO, glam::Vec3::ONE);
        let corners = self.cells + 1;
        let at = |corner: UVec3| {
            self.coarse
                [(corner.x + corner.y * corners.x + corner.z * corners.x * corners.y) as usize]
        };
        let mut value = 0.0;
        let weights = [1.0 - t, t];
        for z in 0..2 {
            for y in 0..2 {
                for x in 0..2 {
                    let weight = weights[x].x * weights[y].y * weights[z].z;
                    value += weight * at(cell + UVec3::new(x as u32, y as u32, z as u32));
                }
            }
        }
        // Where a neighbour has a brick, it holds exact values on the face it shares with this
        // cell. The field changes no faster than a distance does, so its value here differs from
        // the one straight across on that face by at most the distance to the face.
        let h = self.grid.voxel_size;
        let (mut low_bound, mut high_bound) = (f32::NEG_INFINITY, f32::INFINITY);
        for axis in 0..3 {
            for high in [false, true] {
                let Some(neighbour) = (if high {
                    Some(cell[axis] + 1).filter(|&next| next < self.cells[axis])
                } else {
                    cell[axis].checked_sub(1)
                }) else {
                    continue;
                };
                let mut next = cell;
                next[axis] = neighbour;
                if self.table[self.cell_index(next)] == EMPTY {
                    continue;
                }
                let mut face = index;
                face[axis] = if high {
                    (cell[axis] + 1) * BRICK
                } else {
                    cell[axis] * BRICK
                };
                if face[axis] > last[axis] {
                    continue;
                }
                let local = face - next * BRICK;
                let held = self.in_brick(next, local).expect("has a brick");
                let across = face[axis].abs_diff(index[axis]) as f32 * h;
                low_bound = low_bound.max(held - across);
                high_bound = high_bound.min(held + across);
            }
        }
        value.clamp(low_bound.min(high_bound), high_bound)
    }

    /// How many voxels are solid, counted as [`Field::volume`] does. Voxels in bricks are
    /// counted one by one. Other cells are counted whole by their sign, because all their voxels
    /// are at least a band's width from the surface, and so wholly inside or outside.
    pub(crate) fn filled(&self) -> f64 {
        let h = self.grid.voxel_size;
        let mut total = 0.0;
        for cell in box_indices(self.cells) {
            let origin = cell * BRICK;
            // Cells at the far faces of the grid may have fewer voxels.
            let own = (self.grid.resolution - origin).min(UVec3::splat(BRICK));
            let slot = self.table[self.cell_index(cell)];
            total += if slot == EMPTY {
                if self.far(origin, cell) < 0.0 {
                    f64::from(own.element_product())
                } else {
                    0.0
                }
            } else {
                box_indices(own)
                    .map(|local| filled(self.in_brick(cell, local).expect("has a brick"), h))
                    .sum()
            };
        }
        total
    }
}

/// The number of values along each side of the box that decides whether a cell gets a brick:
/// those of its brick, and [`REACH`] more on both sides.
const WINDOW: u32 = SIDE + 2 * REACH;

/// Whether a cell comes close enough to the surface to need a brick. `values` are the
/// [`WINDOW`]³ values in and around the cell, on voxels `voxel_size` wide.
///
/// This is true if the values change sign, or if the one nearest to zero is within
/// [`BAND_VOXELS`] voxels of the surface. The latter is judged by how steep the field is around
/// the cell, but never as less steep than a distance.
fn near_surface(values: &[f32], voxel_size: f32) -> bool {
    let (low, high) = values
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), &value| {
            (low.min(value), high.max(value))
        });
    if low <= 0.0 && high >= 0.0 {
        return true;
    }
    // The most that the field changes between neighbouring voxels.
    let index = |x: u32, y: u32, z: u32| (x + y * WINDOW + z * WINDOW * WINDOW) as usize;
    let mut step = 0.0f32;
    for (x, y, z) in box_indices(UVec3::splat(WINDOW)).map(|i| (i.x, i.y, i.z)) {
        let value = values[index(x, y, z)];
        for (nx, ny, nz) in [(x + 1, y, z), (x, y + 1, z), (x, y, z + 1)] {
            if nx < WINDOW && ny < WINDOW && nz < WINDOW {
                step = step.max((values[index(nx, ny, nz)] - value).abs());
            }
        }
    }
    let steepness = (step / voxel_size).max(1.0);
    low.abs().min(high.abs()) <= BAND_VOXELS * voxel_size * steepness
}

/// The voxel at a corner of the cells, where `corner` counts cells from the grid's first corner.
/// Along an axis where the grid ends before that corner, it is the last voxel.
fn corner_voxel(corner: UVec3, last: UVec3) -> UVec3 {
    (corner * BRICK).min(last)
}

/// Every index in a box of `size`, with x changing fastest.
pub(crate) fn box_indices(size: UVec3) -> impl Iterator<Item = UVec3> {
    (0..size.z).flat_map(move |z| {
        (0..size.y).flat_map(move |y| (0..size.x).map(move |x| UVec3::new(x, y, z)))
    })
}

#[cfg(test)]
mod tests {
    use glam::{Vec2, Vec3};

    use futures_lite::future::block_on;

    use super::*;
    use crate::random::Random;
    use crate::{geometry::Aabb, surface_nets};

    /// A grid whose sides are not a whole number of cells, so that the last cells are partial.
    fn grid() -> SdfGrid {
        let grid = SdfGrid::fit(
            &Aabb::new(Vec3::new(-1.3, -1.1, -1.0), Vec3::new(1.4, 1.2, 1.0)),
            60,
            4,
        )
        .unwrap();
        assert!(
            (grid.resolution % BRICK).cmpne(UVec3::ZERO).all(),
            "{:?}",
            grid.resolution
        );
        grid
    }

    fn values(grid: &SdfGrid, field: impl Fn(Vec3) -> f32) -> Vec<f32> {
        grid.indices()
            .map(|index| field(grid.voxel_center(index)))
            .collect()
    }

    fn sphere(p: Vec3) -> f32 {
        p.length() - 1.0
    }

    /// A hollow ball with a hole bored through it. Its walls are a few voxels thick, and its
    /// surface passes through cells of every kind.
    fn bored_shell(p: Vec3) -> f32 {
        let shell = sphere(p).max(0.85 - p.length());
        let bore = Vec2::new(p.x, p.z).length() - 0.3;
        shell.max(-bore)
    }

    /// Points in the grid and a little past it, the same ones on every run.
    fn points(grid: &SdfGrid, count: usize) -> Vec<Vec3> {
        let bounds = grid.bounds();
        let (min, size) = (bounds.min - 0.2, bounds.extent() + 0.4);
        let mut random = Random(0x9e37_79b9);
        (0..count).map(|_| min + size * random.point()).collect()
    }

    /// Checks that `sparse` gives the same answers as `dense`. In the band, the values must be
    /// the same. Outside it, the sign must be the same, and the value no closer to the surface
    /// than the band. The surface must be the same too.
    fn answers_alike(dense: Field, sparse: Field) {
        let grid = dense.grid;
        let band = BAND_VOXELS * grid.voxel_size;
        let alike = |d: f32, s: f32| {
            d == s || ((d < 0.0) == (s < 0.0) && d.abs() > band && s.abs() >= band)
        };
        for index in grid.indices() {
            let (d, s) = (dense.at(index), sparse.at(index));
            assert!(alike(d, s), "voxel {index}: {d} against {s}");
            assert_eq!(sparse.is_solid(index), s < 0.0, "voxel {index}");
        }
        for p in points(&grid, 20_000) {
            let (d, s) = (dense.sample(p), sparse.sample(p));
            assert!(
                (d - s).abs() < 1e-6 || alike(d, s),
                "at {p}: {d} against {s}"
            );
        }
        // Every value of the sparse field lies between the least and the greatest that it
        // stores.
        let (low, high) = sparse
            .values_held()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), v| {
                (l.min(v), h.max(v))
            });
        for index in grid.indices() {
            let value = sparse.at(index);
            assert!((low..=high).contains(&value), "voxel {index}: {value}");
        }
        let (d, s) = (dense.volume(), sparse.volume());
        assert!((d - s).abs() <= d.abs() * 1e-5, "volume {d} against {s}");
        assert_eq!(dense.extent(&grid.bounds()), sparse.extent(&grid.bounds()));
        let cap = Aabb::new(Vec3::new(-2.0, 0.4, -2.0), Vec3::splat(2.0));
        assert_eq!(dense.extent(&cap), sparse.extent(&cap));
        for offset in [0.0, 0.33, 0.9] {
            let (u, v) = (Vec3::new(1.0, 0.0, 1.0).normalize(), Vec3::Y);
            let point = Vec3::Z * offset;
            assert_eq!(
                dense.extent_in_plane(point, u, v),
                sparse.extent_in_plane(point, u, v)
            );
        }
        let ends = points(&grid, 400);
        // Also cast rays along each axis, which cross many cells without bricks.
        let axes = ends[..60].iter().enumerate().map(|(i, &origin)| {
            let axis = [Vec3::X, Vec3::NEG_Y, Vec3::Z][i % 3];
            [origin - axis * 3.0, axis]
        });
        let pairs = ends
            .chunks(2)
            .map(|pair| [pair[0], pair[1] - pair[0]])
            .chain(axes);
        for [origin, direction] in pairs {
            assert_eq!(
                dense.ray(origin, direction),
                sparse.ray(origin, direction),
                "from {origin} along {direction}"
            );
            for hit in dense.ray(origin, direction) {
                assert_eq!(dense.normal(hit.point), sparse.normal(hit.point));
            }
        }
    }

    #[test]
    fn a_sphere_answers_as_its_dense_field_does() {
        let grid = grid();
        let values = values(&grid, sphere);
        let dense = Field::new(grid, &values).unwrap();
        let sparse = SparseField::from_dense(&dense);
        answers_alike(dense, Field::sparse(&sparse));
    }

    #[test]
    fn a_bored_shell_answers_as_its_dense_field_does() {
        let grid = grid();
        let values = values(&grid, bored_shell);
        let dense = Field::new(grid, &values).unwrap();
        let sparse = SparseField::from_dense(&dense);
        answers_alike(dense, Field::sparse(&sparse));
    }

    /// A solid box has whole cells without bricks inside it, next to bricks along its flat
    /// faces. Its extent is worked out from both. It must match the dense field's in every
    /// region, and each region here cuts through cells.
    #[test]
    fn a_solid_box_has_its_dense_extent_in_every_region() {
        let grid = grid();
        let solid = |p: Vec3| {
            let q = p.abs() - Vec3::new(1.1, 0.9, 0.8);
            q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
        };
        let values = values(&grid, solid);
        let dense = Field::new(grid, &values).unwrap();
        let sparse = SparseField::from_dense(&dense);
        let far_inside = box_indices(sparse.cells())
            .filter(|&cell| !sparse.has_brick(cell) && sparse.far_inside(cell))
            .count();
        assert!(far_inside > 8, "{far_inside} cells wholly inside");
        // A ray crosses such a cell without sampling it, whether or not it runs along an axis.
        let field = Field::sparse(&sparse);
        let middle = grid.voxel_center(sparse.cells() / 2 * BRICK + BRICK / 2);
        for direction in [Vec3::X, Vec3::NEG_Z, Vec3::ONE.normalize()] {
            let uniform = field.uniform_along(middle, direction);
            assert!(
                uniform.is_some_and(|uniform| uniform > 2.5 * grid.voxel_size),
                "along {direction}: {uniform:?}"
            );
        }
        let sparse = Field::sparse(&sparse);
        let corners = points(&grid, 200);
        for pair in corners.chunks(2) {
            let region = Aabb::new(pair[0].min(pair[1]), pair[0].max(pair[1]));
            assert_eq!(
                dense.extent(&region),
                sparse.extent(&region),
                "in {region:?}"
            );
        }
    }

    /// A field far steeper than a distance still gets bricks wherever it changes sign, so its
    /// surface is kept, even though its values leave the band within a voxel of it.
    #[test]
    fn a_steep_field_keeps_its_surface() {
        let grid = grid();
        let values = values(&grid, |p| 20.0 * bored_shell(p));
        let dense = Field::new(grid, &values).unwrap();
        let sparse = SparseField::from_dense(&dense);
        answers_alike(dense, Field::sparse(&sparse));
    }

    /// When cells are small compared to the model, most of them have no brick.
    #[test]
    fn bricks_are_kept_only_near_the_surface() {
        let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 192, 8).unwrap();
        let values = values(&grid, sphere);
        let sparse = SparseField::from_dense(&Field::new(grid, &values).unwrap());
        let (bricks, cells) = (sparse.brick_count(), sparse.cell_count());
        assert_eq!(sparse.cells, (grid.resolution + BRICK - 1) / BRICK);
        assert!(bricks > 0 && bricks * 3 < cells, "{bricks} of {cells}");
    }

    /// Away from the surface, the coarse grid stands in for the field. It is accurate enough for
    /// steps that read far from the surface.
    #[test]
    fn far_from_the_surface_the_field_is_roughly_kept() {
        let grid = grid();
        let values = values(&grid, sphere);
        let dense = Field::new(grid, &values).unwrap();
        let sparse = SparseField::from_dense(&dense);
        let sparse = Field::sparse(&sparse);
        let cell = BRICK as f32 * grid.voxel_size;
        for p in points(&grid, 2_000) {
            let (d, s) = (dense.sample(p), sparse.sample(p));
            assert!((d - s).abs() < cell, "at {p}: {d} against {s}");
        }
    }

    #[test]
    fn a_field_without_a_surface_has_no_bricks() {
        let grid = grid();
        let values = values(&grid, |p| sphere(p - Vec3::splat(10.0)));
        let dense = Field::new(grid, &values).unwrap();
        let sparse = SparseField::from_dense(&dense);
        assert_eq!(sparse.brick_count(), 0);
        let sparse = Field::sparse(&sparse);
        assert_eq!(sparse.volume(), 0.0);
        assert_eq!(sparse.extent(&grid.bounds()), None);
        assert!(sparse.ray(Vec3::splat(-5.0), Vec3::ONE).is_empty());
    }

    /// A sparse field holds more values than it has voxels near the surface. None of them may be solid
    /// unless a voxel is, also where the last cells reach past the grid.
    #[test]
    fn a_field_has_solid_only_if_one_of_its_voxels_is_in_it() {
        let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 43, 0).unwrap();
        assert!(!(grid.resolution % BRICK).cmpeq(UVec3::ZERO).any());
        let last = grid.voxel_center(grid.resolution - 1);
        let ball = |at: Vec3, voxels: f32| move |p: Vec3| p.distance(at) - voxels * grid.voxel_size;
        for (name, values, expected) in [
            ("a ball", values(&grid, ball(Vec3::ZERO, 9.0)), true),
            ("the last voxel", values(&grid, ball(last, 0.5)), true),
            (
                "just past the last voxel",
                values(&grid, ball(last + grid.voxel_size, 1.5)),
                false,
            ),
            ("everything", values(&grid, |_| -1.0), true),
            ("nothing", values(&grid, |_| 1.0), false),
        ] {
            let dense = Field::new(grid, &values).unwrap();
            let sparse = SparseField::from_dense(&dense);
            for field in [dense, Field::sparse(&sparse)] {
                assert_eq!(field.has_solid(), expected, "{name}");
                assert_eq!(field.extent(&grid.bounds()).is_some(), expected, "{name}");
            }
        }
    }

    #[test]
    fn a_field_is_made_of_parts_only_if_they_fit() {
        let grid = grid();
        let values = values(&grid, sphere);
        let dense = Field::new(grid, &values).unwrap();
        let SparseField {
            coarse,
            table,
            bricks,
            ..
        } = SparseField::from_dense(&dense);
        let made = |coarse, table, bricks| SparseField::from_parts(grid, coarse, table, bricks);
        let whole = made(coarse.clone(), table.clone(), bricks.clone()).unwrap();
        answers_alike(dense, Field::sparse(&whole));
        assert!(made(coarse[1..].to_vec(), table.clone(), bricks.clone()).is_none());
        assert!(made(coarse.clone(), table[1..].to_vec(), bricks.clone()).is_none());
        assert!(made(coarse.clone(), table.clone(), bricks[1..].to_vec()).is_none());
        // This table points past the end of the bricks.
        let side = SIDE.pow(3) as usize;
        assert!(made(coarse, table, bricks[side..].to_vec()).is_none());
    }

    /// A field is read voxel by voxel if its surface leaked into cells without bricks. The one
    /// here has no bricks at all, and one corner inside. Its size, its ray crossings and its
    /// mesh must match those of the same values in a dense field.
    #[test]
    fn a_leaked_field_is_read_voxel_by_voxel() {
        let grid = SdfGrid::fit(&Aabb::new(Vec3::ZERO, Vec3::ONE), 16, 0).unwrap();
        let cells = (grid.resolution + BRICK - 1) / BRICK;
        let corners = cells + 1;
        let middle = corners / 2;
        let coarse = box_indices(corners)
            .map(|corner| if corner == middle { -2.0 } else { 2.0 } * grid.voxel_size)
            .collect();
        let table = vec![EMPTY; cells.element_product() as usize];
        let leaked = SparseField::from_parts(grid, coarse, table, Vec::new())
            .unwrap()
            .leaked(true);
        let values: Vec<f32> = box_indices(grid.resolution).map(|v| leaked.at(v)).collect();
        let dense = Field::new(grid, &values).unwrap();
        let sparse = Field::sparse(&leaked);
        let centre = grid.voxel_center(middle * BRICK);
        let origin = Vec3::new(centre.x, centre.y, -1.0);
        assert_eq!(sparse.ray(origin, Vec3::Z), dense.ray(origin, Vec3::Z));
        assert_eq!(sparse.ray(origin, Vec3::Z).len(), 2);
        let region = grid.bounds();
        assert_eq!(sparse.extent(&region), dense.extent(&region));
        assert_eq!(
            block_on(surface_nets(&sparse)).positions,
            block_on(surface_nets(&dense)).positions
        );
        assert!(!block_on(surface_nets(&sparse)).is_empty());
    }
}

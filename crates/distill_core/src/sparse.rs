//! A field kept finely only near its surface: a coarse grid holds it everywhere, and
//! bricks of fine voxels hold it where the surface passes or comes near.
//!
//! The fine grid is cut into cells of [`BRICK`]³ voxels. A cell gets a brick when its
//! values, or those a voxel past it, change sign, or one is within [`BAND_VOXELS`] voxels
//! of the surface, judged by the steepness there, never by one for the whole field: a
//! steep field keeps as many voxels about its surface as a distance does. A brick holds
//! (`BRICK` + 1)³ values: its own voxels and the first layer of the cells after it, which
//! those cells hold too, so sampling anywhere in a brick's cell needs nothing else. The
//! coarse grid holds the field at the cells' corners.
//!
//! Through [`Field`], a sparse field answers as the dense one it was made from does
//! wherever a brick holds the voxels the answer reads: within the band, and so at the
//! surface and its normals. For a field no steeper than a distance that is certain; for a
//! steeper one it rests on the steepness about each cell. Elsewhere it interpolates the
//! corners of the voxel's cell, all a band's width or more from the surface on one side, so
//! it has the dense field's sign everywhere and is never nearer the surface than the band.
//! The solid's surface, its volume, extent and every ray's crossings are the dense field's.
//! A sparse field made otherwise, as the GPU makes one from its parts
//! ([`SparseField::from_parts`]), answers so only if its bricks are where these rules put
//! them: one missing bricks where the surface is, as a step that ran out of them leaves,
//! has the coarse grid's sign there, and the surface can be lost.

use glam::{IVec3, UVec3};

use crate::{
    field::{Field, filled},
    grid::SdfGrid,
};

/// Fine voxels along each side of a brick.
pub const BRICK: u32 = 8;

/// Values a brick holds along each side: its own and the next cell's first layer.
const SIDE: u32 = BRICK + 1;

/// How near the surface, in voxels, a value must be for its cell to get a brick: past the
/// farthest voxel a normal at the surface reads, its central differences a voxel either
/// way interpolated between voxels, at most √6 voxels from where it crosses.
pub const BAND_VOXELS: f32 = 3.0;

/// How far past its cell, in voxels, a cell's steepness is judged: the field between a
/// crossing just outside the cell and the voxels inside it a normal reads.
const REACH: u32 = 1;

/// A cell without a brick, in the table.
const EMPTY: u32 = u32::MAX;

/// A field on a grid, kept as a coarse grid with bricks near the surface; read it through
/// [`Field::sparse`].
#[derive(Clone, Debug)]
pub struct SparseField {
    grid: SdfGrid,
    /// Cells along each axis: the fine resolution over [`BRICK`], rounded up.
    cells: UVec3,
    /// The field at the cells' corners, `cells + 1` of them along each axis, x fastest.
    coarse: Vec<f32>,
    /// Each cell's brick, as its place in `bricks`, or [`EMPTY`].
    table: Vec<u32>,
    /// The bricks, [`SIDE`]³ values each, x fastest.
    bricks: Vec<f32>,
    /// Whether its surface may reach a cell without a brick: see [`Self::leaked`].
    leaked: bool,
}

impl SparseField {
    /// The sparse field holding `field`.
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
            // Past the grid's faces, the nearest voxel's value, as sampling holds it.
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

    /// The sparse field on `grid` made of its parts, as the GPU holds one: `coarse`, the
    /// field at the cells' corners, `cells + 1` along each axis, x fastest; `table`, each
    /// cell's brick or `u32::MAX`; and `bricks`, (`BRICK` + 1)³ values each, x fastest.
    /// `None` if the parts do not fit the grid or each other.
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

    /// The field, its surface known to reach cells without a brick, as a step's can that
    /// is steeper than its corners show and still leaked after its rounds: readers then
    /// read those cells voxel by voxel, rather than taking each as of one sign.
    pub fn leaked(self, leaked: bool) -> Self {
        Self { leaked, ..self }
    }

    /// Whether every cell without a brick is of one sign, and so are the voxels past it its
    /// brick would hold: true unless the field [`Self::leaked`].
    pub(crate) fn one_sign_without_bricks(&self) -> bool {
        !self.leaked
    }

    pub fn grid(&self) -> SdfGrid {
        self.grid
    }

    /// The field at the cells' corners: see [`Self::from_parts`].
    pub fn coarse(&self) -> &[f32] {
        &self.coarse
    }

    /// Each cell's brick, or `u32::MAX`: see [`Self::from_parts`].
    pub fn table(&self) -> &[u32] {
        &self.table
    }

    /// The bricks' values: see [`Self::from_parts`].
    pub fn bricks(&self) -> &[f32] {
        &self.bricks
    }

    /// How many cells there are, and how many have a brick.
    pub fn cell_count(&self) -> usize {
        self.table.len()
    }

    pub fn brick_count(&self) -> usize {
        self.bricks.len() / SIDE.pow(3) as usize
    }

    fn cell_index(&self, cell: UVec3) -> usize {
        (cell.x + cell.y * self.cells.x + cell.z * self.cells.x * self.cells.y) as usize
    }

    /// Cells along each axis.
    #[cfg(test)]
    pub(crate) fn cells(&self) -> UVec3 {
        self.cells
    }

    /// Whether `cell` has a brick.
    pub(crate) fn has_brick(&self, cell: UVec3) -> bool {
        self.table[self.cell_index(cell)] != EMPTY
    }

    /// Whether `cell`, which has no brick, is inside the solid: every value in it is a
    /// band's width or more from the surface, on one side.
    pub(crate) fn far_inside(&self, cell: UVec3) -> bool {
        self.far(cell * BRICK, cell) < 0.0
    }

    /// Whether every voxel from `low` to `high` is inside the solid, or every one outside it,
    /// as far as their cells tell: `None` if one has a brick, or they are on both sides. Not
    /// for a field that [`Self::leaked`].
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

    /// The cells with bricks, by their place along each axis.
    pub(crate) fn brick_cells(&self) -> impl Iterator<Item = UVec3> + '_ {
        box_indices(self.cells).filter(|&cell| self.table[self.cell_index(cell)] != EMPTY)
    }

    /// The value at `local` in `cell`'s brick, if it has one.
    fn in_brick(&self, cell: UVec3, local: UVec3) -> Option<f32> {
        let slot = self.table[self.cell_index(cell)];
        (slot != EMPTY).then(|| {
            let offset = local.x + local.y * SIDE + local.z * SIDE * SIDE;
            self.bricks[slot as usize * SIDE.pow(3) as usize + offset as usize]
        })
    }

    /// The field at voxel `index`'s centre: from a brick holding it, the cell's own or,
    /// for a voxel on a cell's low faces, the brick of a cell before, which holds it too;
    /// otherwise from the coarse grid.
    pub(crate) fn at(&self, index: UVec3) -> f32 {
        let (cell, local) = (index / BRICK, index % BRICK);
        if let Some(value) = self.in_brick(cell, local) {
            return value;
        }
        // Along each axis, the cell itself, then the one before where it holds the voxel.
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

    /// The field at voxel `index` and the seven after it along the axes, bit 0 of each one's
    /// place standing for +x, bit 1 for +y and bit 2 for +z.
    pub(crate) fn cube(&self, index: UVec3) -> [f32; 8] {
        let (cell, local) = (index / BRICK, index % BRICK);
        let slot = self.table[self.cell_index(cell)];
        let step = |i: usize| UVec3::new(i as u32 & 1, (i as u32 >> 1) & 1, (i as u32 >> 2) & 1);
        if slot == EMPTY {
            return std::array::from_fn(|i| self.at(index + step(i)));
        }
        // All are in the brick, which holds the first layer of the cells after it.
        let brick = &self.bricks[slot as usize * SIDE.pow(3) as usize..][..SIDE.pow(3) as usize];
        std::array::from_fn(|i| {
            let at = local + step(i);
            brick[(at.x + at.y * SIDE + at.z * SIDE * SIDE) as usize]
        })
    }

    /// The field at voxel `index`, in `cell`, which has no brick: its corners interpolated.
    /// Every value in the cell is a band's width or more from the surface, on one side, so
    /// its corners are too, and so is what lies between them.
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
        // Each face of the cell a neighbour's brick holds bounds the field here: it changes
        // no faster than a distance, so it is within the distance to the face of the value
        // there, straight across.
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

    /// How many voxels are solid, as [`Field::volume`] counts them: voxel by voxel in
    /// bricks, and whole cells by their sign elsewhere, where every voxel is a band's width
    /// or more from the surface, so wholly in or out.
    pub(crate) fn filled(&self) -> f64 {
        let h = self.grid.voxel_size;
        let mut total = 0.0;
        for cell in box_indices(self.cells) {
            let origin = cell * BRICK;
            // A cell at the grid's far faces may have fewer voxels.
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

/// The values a cell's brick is chosen by along each side: its brick's and [`REACH`] more
/// either way.
const WINDOW: u32 = SIDE + 2 * REACH;

/// Whether a cell whose [`WINDOW`]³ values are `values`, on voxels `voxel_size` wide, comes
/// within the band of the surface: whether its values change sign, or the nearest to zero
/// is within [`BAND_VOXELS`] voxels of it at the cell's own steepness, or at a distance's
/// where the cell is shallower.
fn near_surface(values: &[f32], voxel_size: f32) -> bool {
    let (low, high) = values
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), &value| {
            (low.min(value), high.max(value))
        });
    if low <= 0.0 && high >= 0.0 {
        return true;
    }
    // The most the field changes between neighbours.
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

/// The voxel at the corner of cells `corner` away from the grid's first: the corner's own,
/// or the last along an axis where the grid ends before it.
fn corner_voxel(corner: UVec3, last: UVec3) -> UVec3 {
    (corner * BRICK).min(last)
}

/// Every index in a box of `size`, x fastest.
pub(crate) fn box_indices(size: UVec3) -> impl Iterator<Item = UVec3> {
    (0..size.z).flat_map(move |z| {
        (0..size.y).flat_map(move |y| (0..size.x).map(move |x| UVec3::new(x, y, z)))
    })
}

#[cfg(test)]
mod tests {
    use glam::{Vec2, Vec3};

    use super::*;
    use crate::{geometry::Aabb, surface_nets};

    /// A grid whose sides are not whole cells, so the last cells are partial.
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

    /// A hollow ball with a hole bored through it: walls a few voxels thick, and surface in
    /// cells of every kind.
    fn bored_shell(p: Vec3) -> f32 {
        let shell = sphere(p).max(0.85 - p.length());
        let bore = Vec2::new(p.x, p.z).length() - 0.3;
        shell.max(-bore)
    }

    /// Points in and a little past the grid, the same each run.
    fn points(grid: &SdfGrid, count: usize) -> Vec<Vec3> {
        let bounds = grid.bounds();
        let (min, size) = (bounds.min - 0.2, bounds.extent() + 0.4);
        let mut state = 0x9e37_79b9_u32;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32
        };
        (0..count)
            .map(|_| min + size * Vec3::new(next(), next(), next()))
            .collect()
    }

    /// Checks `sparse` answers as `dense` does: the same values in the band, the same sign
    /// and no nearer the surface outside it, and the same surface.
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
        // What the sparse field is made of bounds every value it gives.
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
        // And along each axis, through cells without bricks a long way.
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

    /// A solid box fills whole cells without bricks, inside, against bricks on its flat
    /// faces: its extent, found from those cells and the bricks they meet, is the dense
    /// field's in every region, each cutting through cells.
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
        // A ray crosses such a cell without sampling it, along an axis or not.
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

    /// A field far steeper than a distance still gets bricks wherever it changes sign, so
    /// its surface is kept, though its values pass the band within a voxel of it.
    #[test]
    fn a_steep_field_keeps_its_surface() {
        let grid = grid();
        let values = values(&grid, |p| 20.0 * bored_shell(p));
        let dense = Field::new(grid, &values).unwrap();
        let sparse = SparseField::from_dense(&dense);
        answers_alike(dense, Field::sparse(&sparse));
    }

    /// At a resolution where cells are small beside the model, most have no brick.
    #[test]
    fn bricks_are_kept_only_near_the_surface() {
        let grid = SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 192, 8).unwrap();
        let values = values(&grid, sphere);
        let sparse = SparseField::from_dense(&Field::new(grid, &values).unwrap());
        let (bricks, cells) = (sparse.brick_count(), sparse.cell_count());
        assert_eq!(sparse.cells, (grid.resolution + BRICK - 1) / BRICK);
        assert!(bricks > 0 && bricks * 3 < cells, "{bricks} of {cells}");
    }

    /// Away from the surface, the coarse grid stands in for the field, near enough for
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
        // A table pointing past the bricks.
        let side = SIDE.pow(3) as usize;
        assert!(made(coarse, table, bricks[side..].to_vec()).is_none());
    }

    /// A field whose surface leaked into cells without bricks, here one with none at all and
    /// a corner inside, is read voxel by voxel: its size, its rays and its mesh are those of
    /// the same values held dense.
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
            surface_nets(&sparse).positions,
            surface_nets(&dense).positions
        );
        assert!(!surface_nets(&sparse).is_empty());
    }
}

//! Answers questions about a field, such as how large the solid is, where a ray meets its surface,
//! and what the value at a point is. The app measures models this way, from the voxels alone.

use glam::{IVec3, UVec3, Vec2, Vec3};

use crate::{
    geometry::Aabb,
    grid::SdfGrid,
    sparse::{BRICK, SparseField, box_indices},
};

/// A field on the CPU, ready to be measured: its volume, how far it reaches, and where a ray hits
/// it.
///
/// The app gets one by copying the result of a pipeline back from the GPU. It is used for the
/// measurements in the panel, for exports, and for the ruler. Values are negative inside the solid.
///
/// It can hold a value for every voxel, or be a [`SparseField`], which only has them near the
/// surface. Both answer the same questions. The docs of [`SparseField`] say where the answers can
/// differ.
#[derive(Clone, Copy, Debug)]
pub struct Field<'a> {
    /// Where the voxels are.
    pub grid: SdfGrid,
    values: Values<'a>,
}

#[derive(Clone, Copy, Debug)]
enum Values<'a> {
    /// One value per voxel, in the grid's storage order.
    Dense(&'a [f32]),
    Sparse(&'a SparseField),
}

/// Where a ray crosses the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// The place itself.
    pub point: Vec3,
    /// The distance along the ray, from its origin.
    pub distance: f32,
    /// Whether the ray passes from outside to inside here. It is false when the ray is leaving
    /// the solid.
    pub entering: bool,
}

/// The distance between samples along a ray, in voxels. It is small enough that a ray does not
/// step over a wall two voxels thick.
const RAY_STEP_VOXELS: f32 = 0.5;

/// How many times the interval around a crossing is halved to place the crossing. The result is
/// accurate to far less than a voxel.
const BISECTIONS: u32 = 24;

/// The steps from a voxel to the six that share a face with it.
const NEIGHBOURS: [IVec3; 6] = [
    IVec3::X,
    IVec3::NEG_X,
    IVec3::Y,
    IVec3::NEG_Y,
    IVec3::Z,
    IVec3::NEG_Z,
];

/// A box of voxels or cells, from `first` to `last`, including both.
#[derive(Clone, Copy)]
struct IndexBox {
    first: UVec3,
    last: UVec3,
}

impl IndexBox {
    /// Every index in the box, with x changing fastest.
    fn iter(self) -> impl Iterator<Item = UVec3> {
        box_indices(self.last - self.first + 1).map(move |index| self.first + index)
    }
}

impl<'a> Field<'a> {
    /// The field that `values` holds on `grid`, or `None` if there is not exactly one value per
    /// voxel.
    pub fn new(grid: SdfGrid, values: &'a [f32]) -> Option<Self> {
        (values.len() == grid.voxel_count()).then_some(Self {
            grid,
            values: Values::Dense(values),
        })
    }

    /// The field that `sparse` holds.
    pub fn sparse(sparse: &'a SparseField) -> Self {
        Self {
            grid: sparse.grid(),
            values: Values::Sparse(sparse),
        }
    }

    /// The sparse field, if every cell without a brick can be treated as lying wholly on one
    /// side of the surface. Code that uses this skips over such cells whole. For a dense field,
    /// or a sparse one that leaked, this is `None`, and the field has to be read voxel by voxel.
    pub(crate) fn by_cells(&self) -> Option<&'a SparseField> {
        match self.values {
            Values::Sparse(sparse) if sparse.one_sign_without_bricks() => Some(sparse),
            _ => None,
        }
    }

    /// The values the field is stored as. For a dense field, that is the value of every voxel.
    /// For a sparse field, it is the values at the coarse corners and in the bricks, which are
    /// far fewer.
    ///
    /// Every value that [`Self::at`] gives lies between the least and the greatest of these,
    /// because values away from the bricks are interpolated from the corners.
    pub fn values_held(&self) -> Box<dyn Iterator<Item = f32> + '_> {
        match self.values {
            Values::Dense(values) => Box::new(values.iter().copied()),
            Values::Sparse(sparse) => {
                Box::new(sparse.coarse().iter().chain(sparse.bricks()).copied())
            }
        }
    }

    /// The field at the centre of voxel `index`.
    pub fn at(&self, index: UVec3) -> f32 {
        match self.values {
            Values::Dense(values) => values[self.grid.linear_index(index)],
            Values::Sparse(sparse) => sparse.at(index),
        }
    }

    /// The cubes of eight neighbouring voxels that the surface may pass through, each given by
    /// its lowest voxel.
    ///
    /// For a dense field, or a sparse one that leaked, that is every cube in the grid. For other
    /// sparse fields, it is the cubes in cells with bricks. The voxels of a cube all lie in one
    /// cell's brick, and where a cell has no brick, the values that its brick would hold all
    /// have the same sign.
    pub(crate) fn cells_that_may_cross(&self) -> Box<dyn Iterator<Item = UVec3> + Send + '_> {
        let cubes = self.grid.resolution.saturating_sub(UVec3::ONE);
        match self.by_cells() {
            None => Box::new(box_indices(cubes)),
            Some(sparse) => Box::new(sparse.brick_cells().flat_map(move |cell| {
                let origin = cell * BRICK;
                let own = cubes.saturating_sub(origin).min(UVec3::splat(BRICK));
                box_indices(own).map(move |local| origin + local)
            })),
        }
    }

    /// Whether the centre of voxel `index` is in the solid, meaning that [`Self::at`] is
    /// negative there. The value itself is not computed when the voxel's cell lies wholly on one
    /// side of the surface.
    pub fn is_solid(&self, index: UVec3) -> bool {
        let known = (self.by_cells()).and_then(|sparse| sparse.side_between(index, index));
        known.unwrap_or_else(|| self.at(index) < 0.0)
    }

    /// The field at voxel `index` and at the seven voxels after it along the axes. In each one's
    /// position in the array, bit 0 stands for +x, bit 1 for +y and bit 2 for +z.
    pub(crate) fn cube(&self, index: UVec3) -> [f32; 8] {
        match self.values {
            Values::Dense(_) => std::array::from_fn(|i| {
                let i = i as u32;
                self.at(index + UVec3::new(i & 1, (i >> 1) & 1, (i >> 2) & 1))
            }),
            Values::Sparse(sparse) => sparse.cube(index),
        }
    }

    /// The field at `p`, interpolated between voxel centres. Outside the grid, it is the value
    /// at the grid's nearest edge. This matches `sample_sdf` in scripts.
    pub fn sample(&self, p: Vec3) -> f32 {
        let g = (p - self.grid.min) / self.grid.voxel_size - 0.5;
        trilinear(self.grid.resolution, g, |index| self.at(index))
    }

    /// The direction in which the field rises fastest at `p`, from central differences one voxel
    /// apart. Near the surface, it points out of the solid, perpendicular to the surface. It is
    /// `None` where the field is flat.
    pub fn normal(&self, p: Vec3) -> Option<Vec3> {
        let h = self.grid.voxel_size;
        let difference = |axis: Vec3| self.sample(p + axis * h) - self.sample(p - axis * h);
        Vec3::new(
            difference(Vec3::X),
            difference(Vec3::Y),
            difference(Vec3::Z),
        )
        .try_normalize()
    }

    /// The solid's volume. A voxel counts in full when its centre is at least half a voxel
    /// inside, and not at all when its centre is at least half a voxel outside. In between, it
    /// counts in part, as the surface crosses it. This is exact for a flat surface perpendicular
    /// to an axis.
    pub fn volume(&self) -> f32 {
        let h = self.grid.voxel_size;
        let filled = match self.values {
            Values::Dense(values) => values.iter().map(|&value| filled(value, h)).sum(),
            Values::Sparse(sparse) => sparse.filled(),
        };
        (filled * f64::from(h).powi(3)) as f32
    }

    /// Whether `p` is in the solid, meaning that [`Self::sample`] is negative there. The value
    /// itself is not computed when every voxel it would read is in cells on one side of the
    /// surface.
    fn is_inside(&self, p: Vec3) -> bool {
        let known = self.by_cells().and_then(|sparse| {
            let base = ((p - self.grid.min) / self.grid.voxel_size - 0.5).floor();
            let voxel = |index: IVec3| {
                let last = self.grid.resolution.as_ivec3() - 1;
                index.clamp(IVec3::ZERO, last).as_uvec3()
            };
            let base = base.as_ivec3();
            sparse.side_between(voxel(base), voxel(base + 1))
        });
        known.unwrap_or_else(|| self.sample(p) < 0.0)
    }

    /// The rectangle around the part of the solid that a plane cuts through. The plane passes
    /// through `point` and is spanned by `u` and `v`, which must be unit vectors perpendicular
    /// to each other. The rectangle is returned as its two opposite corners, measured along `u`
    /// and `v` from `point`.
    ///
    /// The plane is sampled one voxel apart, within the grid. Each side of the rectangle lies
    /// where the surface crosses between a sample inside and the next one outside, found by
    /// interpolating between the two. The result is `None` when no sample is inside.
    pub fn extent_in_plane(&self, point: Vec3, u: Vec3, v: Vec3) -> Option<(Vec2, Vec2)> {
        let h = self.grid.voxel_size;
        let bounds = self.grid.bounds();
        // Reaches far enough each way to cross the whole grid, whichever way the plane faces.
        let reach = (bounds.max - bounds.min).length() / 2.0 + (point - bounds.center()).length();
        let count = (reach / h).ceil() as i32;
        let at = |i: i32, j: i32| {
            let p = point + u * (i as f32 * h) + v * (j as f32 * h);
            (p.cmpge(bounds.min).all() && p.cmple(bounds.max).all()).then_some(p)
        };
        let inside = |i: i32, j: i32| at(i, j).is_some_and(|p| self.is_inside(p));

        // From each side, move inwards to the first line of samples that has one inside.
        let mut all = -count..=count;
        let column = |i: &i32| (-count..=count).any(|j| inside(*i, j));
        let left = all.clone().find(column)?;
        let right = all.clone().rev().find(column)?;
        let row = |j: &i32| (left..=right).any(|i| inside(i, *j));
        let low = all.clone().find(row)?;
        let high = all.rfind(row)?;

        // If sample `(i, j)` is inside and the next one in the given direction is outside, this
        // is how far past the sample the surface lies. Only the outermost lines need this, as
        // the lines further in cannot reach further out.
        let past = |i: i32, j: i32, di: i32, dj: i32| {
            let inside = self.sample(at(i, j)?);
            let outside = self.sample(at(i + di, j + dj)?);
            (inside < 0.0 && outside >= 0.0).then_some(inside / (inside - outside) * h)
        };
        let furthest =
            |past: &mut dyn Iterator<Item = Option<f32>>| past.flatten().fold(0.0, f32::max);
        let across = |i, di| furthest(&mut (low..=high).map(|j| past(i, j, di, 0)));
        let along = |j, dj| furthest(&mut (left..=right).map(|i| past(i, j, 0, dj)));
        let min = Vec2::new(left as f32, low as f32) * h;
        let max = Vec2::new(right as f32, high as f32) * h;
        Some((
            min - Vec2::new(across(left, -1), along(low, -1)),
            max + Vec2::new(across(right, 1), along(high, 1)),
        ))
    }

    /// Whether there is any solid at all. This is much quicker than looking for its [`extent`](Self::extent).
    pub fn has_solid(&self) -> bool {
        // Each value that a sparse field holds is that of a voxel too: the corners of its cells are
        // voxels, and where a brick reaches past the grid, it repeats the last one.
        self.values_held().any(|value| value < 0.0)
    }

    /// The box around the part of the solid within `region`. It contains every voxel centre
    /// inside the solid. It also contains every point where the surface crosses between such a
    /// voxel and a neighbour outside, found by interpolating between the two. The result is
    /// `None` when no voxel centre in `region` is inside the solid.
    pub fn extent(&self, region: &Aabb) -> Option<Aabb> {
        let voxels = self.voxels_in(region)?;
        let found = match self.by_cells() {
            Some(sparse) => self.extent_by_cells(sparse, region, voxels),
            None => voxels.iter().fold(Aabb::EMPTY, |found, voxel| {
                self.grow_by_voxel(found, voxel, region)
            }),
        };
        (!found.is_empty()).then_some(found)
    }

    /// The voxels whose centres lie in `region`, or `None` if none do.
    fn voxels_in(&self, region: &Aabb) -> Option<IndexBox> {
        let grid = &self.grid;
        let first = ((region.min - grid.min) / grid.voxel_size - 0.5).ceil();
        let last = ((region.max - grid.min) / grid.voxel_size - 0.5).floor();
        let first = first.max(Vec3::ZERO);
        let last = last.min((grid.resolution - 1).as_vec3());
        first.cmple(last).all().then(|| IndexBox {
            first: first.as_uvec3(),
            last: last.as_uvec3(),
        })
    }

    /// Grows `found` to contain the centre of `voxel`, if that is inside the solid, and the
    /// points within `region` where the surface crosses between it and each neighbour outside.
    fn grow_by_voxel(&self, found: Aabb, voxel: UVec3, region: &Aabb) -> Aabb {
        let value = self.at(voxel);
        if value >= 0.0 {
            return found;
        }
        let grid = &self.grid;
        let centre = grid.voxel_center(voxel);
        let mut found = found.grow(centre);
        for step in NEIGHBOURS {
            let next = voxel.as_ivec3() + step;
            if next.cmplt(IVec3::ZERO).any() || next.cmpge(grid.resolution.as_ivec3()).any() {
                continue;
            }
            let outside = self.at(next.as_uvec3());
            if outside >= 0.0 {
                let t = value / (value - outside);
                let crossing = centre + step.as_vec3() * grid.voxel_size * t;
                found = found.grow(crossing.clamp(region.min, region.max));
            }
        }
        found
    }

    /// [`Field::extent`] for a sparse field, whose cells without a brick are wholly inside or
    /// wholly outside.
    ///
    /// Cells wholly inside are added first, each as the box around its voxels' centres. Then the
    /// cells that are not wholly outside are visited voxel by voxel. A cell is skipped if
    /// everything it could add is already in the box: its voxels' centres, and the crossings
    /// within a voxel of them. So cells wholly inside are only visited at the edge of what has
    /// been found.
    fn extent_by_cells(&self, sparse: &SparseField, region: &Aabb, voxels: IndexBox) -> Aabb {
        let grid = &self.grid;
        let cells = IndexBox {
            first: voxels.first / BRICK,
            last: voxels.last / BRICK,
        };
        // The voxels of `cell` whose centres lie in the region.
        let clipped = |cell: UVec3| IndexBox {
            first: (cell * BRICK).max(voxels.first),
            last: ((cell + 1) * BRICK - 1).min(voxels.last),
        };
        let inside = |cell: UVec3| !sparse.has_brick(cell) && sparse.far_inside(cell);

        let mut found = Aabb::EMPTY;
        for voxels in cells.iter().filter(|&cell| inside(cell)).map(clipped) {
            found = found
                .grow(grid.voxel_center(voxels.first))
                .grow(grid.voxel_center(voxels.last));
        }
        for cell in cells.iter() {
            if !sparse.has_brick(cell) && !inside(cell) {
                continue;
            }
            let voxels = clipped(cell);
            let reach = Aabb::new(
                (grid.voxel_center(voxels.first) - grid.voxel_size).max(region.min),
                (grid.voxel_center(voxels.last) + grid.voxel_size).min(region.max),
            );
            if !found.is_empty() && found.contains(&reach) {
                continue;
            }
            for voxel in voxels.iter() {
                found = self.grow_by_voxel(found, voxel, region);
            }
        }
        found
    }

    /// How far a ray can go from `p` along the unit vector `direction` before a sample might
    /// show the surface. This is the distance over which every sample reads voxels of the same
    /// sign.
    ///
    /// It applies in a sparse field's cell without a brick. The voxels of such a cell, and the
    /// first layer past it, are all at least a band's width from the surface, on the same side.
    /// A sample reads a cube of eight voxels, so the distance ends where the lowest voxel of
    /// that cube leaves the cell.
    ///
    /// The result is `None` for a dense field or one that leaked, in a cell with a brick, and
    /// where the grid's edge cuts the cube.
    pub(crate) fn uniform_along(&self, p: Vec3, direction: Vec3) -> Option<f32> {
        let sparse = self.by_cells()?;
        let h = self.grid.voxel_size;
        let base = ((p - self.grid.min) / h - 0.5).floor();
        let most = (self.grid.resolution.as_ivec3() - 2).as_vec3();
        if base.cmplt(Vec3::ZERO).any() || base.cmpgt(most).any() {
            return None;
        }
        let cell = base.as_uvec3() / BRICK;
        if sparse.has_brick(cell) {
            return None;
        }
        // The cube's lowest voxel can be any voxel of the cell, except the last one in the grid
        // along an axis, which has no voxel after it.
        let low = (cell * BRICK).as_vec3();
        let high = ((cell * BRICK).as_vec3() + (BRICK - 1) as f32).min(most);
        // The positions at which the cube's lowest voxel leaves that range.
        let from = self.grid.min + (low + 0.5) * h;
        let to = self.grid.min + (high + 1.5) * h;
        let leave = Vec3::select(direction.cmpgt(Vec3::ZERO), to, from);
        // The ray never leaves along an axis that it does not move along.
        let along = (leave - p) / direction;
        let along = Vec3::select(direction.cmpeq(Vec3::ZERO), Vec3::INFINITY, along);
        let distance = along.min_element();
        (distance > 0.0).then_some(distance)
    }

    /// Every place within the grid where the ray from `origin` along `direction` crosses the
    /// surface, nearest first. The crossings alternate between entering and leaving the solid.
    /// `direction` need not be a unit vector; if it is zero, there are no crossings.
    pub fn ray(&self, origin: Vec3, direction: Vec3) -> Vec<Hit> {
        self.hits(origin, direction).collect()
    }

    /// The crossings that [`Self::ray`] gives, found one at a time as they are asked for. A
    /// caller that only wants the first one of some kind can stop there, and the rest of the ray
    /// is never sampled.
    pub fn hits(&self, origin: Vec3, direction: Vec3) -> Hits<'_> {
        let none = Hits {
            field: *self,
            origin,
            direction: Vec3::ZERO,
            enter: 0.0,
            exit: 0.0,
            k: 0,
            t: 0.0,
            previous: 0.0,
        };
        let Some(direction) = direction.try_normalize() else {
            return none;
        };
        let bounds = self.grid.bounds();
        // Find the part of the ray within the grid, by the slab method.
        let inverse = direction.recip();
        let a = (bounds.min - origin) * inverse;
        let b = (bounds.max - origin) * inverse;
        let enter = a.min(b).max_element().max(0.0);
        let exit = a.max(b).min_element();
        if enter > exit {
            return none;
        }
        Hits {
            field: *self,
            origin,
            direction,
            enter,
            exit,
            k: 0,
            t: enter,
            previous: self.sample(origin + direction * enter),
        }
    }
}

/// The places where a ray crosses a field's surface, nearest first: see [`Field::hits`].
///
/// Samples are a fixed step apart, starting where the ray enters the grid. Each sample's
/// position is computed from its number instead of by adding up steps, so a sparse field that
/// skips some samples finds the same crossings as a dense one.
pub struct Hits<'a> {
    field: Field<'a>,
    origin: Vec3,
    /// A unit vector, or zero for a ray that meets nothing.
    direction: Vec3,
    /// The distances at which the ray enters and leaves the grid.
    enter: f32,
    exit: f32,
    /// The number of the last sample, its distance along the ray, and the field's value there.
    k: u32,
    t: f32,
    previous: f32,
}

impl Hits<'_> {
    fn step(&self) -> f32 {
        self.field.grid.voxel_size * RAY_STEP_VOXELS
    }

    fn at(&self, k: u32) -> f32 {
        (self.enter + k as f32 * self.step()).min(self.exit)
    }

    fn value(&self, t: f32) -> f32 {
        self.field.sample(self.origin + self.direction * t)
    }
}

impl Iterator for Hits<'_> {
    type Item = Hit;

    fn next(&mut self) -> Option<Hit> {
        if self.direction == Vec3::ZERO {
            return None;
        }
        while self.t < self.exit {
            let t = self.t;
            // A cell without a brick has the same sign throughout, so skip to the last sample in
            // it. The samples in between have the same sign.
            if let Some(uniform) = self
                .field
                .uniform_along(self.origin + self.direction * t, self.direction)
            {
                let last = ((t + uniform - self.enter) / self.step()).floor() as u32;
                // Find the last sample strictly before the end of the cell, as rounding may
                // place one exactly on its edge.
                if let Some(last) = (self.k + 1..=last).rev().find(|&last| {
                    let t_last = self.at(last);
                    t_last < t + uniform && t_last < self.exit
                }) {
                    self.k = last;
                    self.t = self.at(last);
                    self.previous = self.value(self.t);
                    continue;
                }
            }
            self.k += 1;
            let next = self.at(self.k);
            let current = self.value(next);
            let previous = std::mem::replace(&mut self.previous, current);
            self.t = next;
            if (previous < 0.0) == (current < 0.0) {
                continue;
            }
            let entering = previous >= 0.0;
            let (mut low, mut high) = (t, next);
            for _ in 0..BISECTIONS {
                let middle = (low + high) / 2.0;
                if (self.value(middle) < 0.0) == entering {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            let distance = (low + high) / 2.0;
            return Some(Hit {
                point: self.origin + self.direction * distance,
                distance,
                entering,
            });
        }
        None
    }
}

/// Interpolates at `g` between the values that `value` gives on a grid of `resolution`. `g` is
/// measured from the grid's first value, in units of the grid's spacing. Past the grid, the
/// result is the value at its nearest edge.
pub(crate) fn trilinear(resolution: UVec3, g: Vec3, value: impl Fn(UVec3) -> f32) -> f32 {
    let last = resolution.as_ivec3() - 1;
    let base = g.floor();
    let f = (g - base).clamp(Vec3::ZERO, Vec3::ONE);
    let base = base.as_ivec3();
    let index = |offset: glam::IVec3| (base + offset).clamp(glam::IVec3::ZERO, last).as_uvec3();
    let corner = |x: i32, y: i32, z: i32| value(index(glam::IVec3::new(x, y, z)));
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), f.x);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), f.x);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), f.x);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), f.x);
    lerp(lerp(x00, x10, f.y), lerp(x01, x11, f.y), f.z)
}

/// How much of a voxel that holds `value` is solid, by the rule that [`Field::volume`] uses.
pub(crate) fn filled(value: f32, voxel_size: f32) -> f64 {
    f64::from((0.5 - value / voxel_size).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact distance to a unit sphere, on a grid that reaches a little past it.
    fn sphere_values(grid: &SdfGrid) -> Vec<f32> {
        grid.indices()
            .map(|index| grid.voxel_center(index).length() - 1.0)
            .collect()
    }

    fn grid() -> SdfGrid {
        SdfGrid::fit(&Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)), 48, 4).unwrap()
    }

    fn everywhere() -> Aabb {
        Aabb::new(Vec3::splat(f32::NEG_INFINITY), Vec3::splat(f32::INFINITY))
    }

    #[test]
    fn a_plane_through_a_sphere_meets_it_in_a_circle() {
        let grid = grid();
        let values = sphere_values(&grid);
        let field = Field::new(grid, &values).unwrap();
        // A plane through the centre cuts a circle of radius 1, and one 0.6 away from it cuts a
        // circle of radius 0.8.
        for (offset, radius) in [(0.0, 1.0), (0.6, 0.8)] {
            let (min, max) = field
                .extent_in_plane(Vec3::Z * offset, Vec3::X, Vec3::Y)
                .unwrap();
            assert!(
                min.abs_diff_eq(Vec2::splat(-radius), 0.01),
                "{min} at {offset}"
            );
            assert!(
                max.abs_diff_eq(Vec2::splat(radius), 0.01),
                "{max} at {offset}"
            );
        }
        // A tilted plane gives the same.
        let (u, v) = (Vec3::new(1.0, 0.0, 1.0).normalize(), Vec3::Y);
        let (min, max) = field.extent_in_plane(Vec3::ZERO, u, v).unwrap();
        assert!(min.abs_diff_eq(Vec2::splat(-1.0), 0.02), "{min}");
        assert!(max.abs_diff_eq(Vec2::splat(1.0), 0.02), "{max}");
        // A plane past the sphere cuts nothing.
        assert_eq!(field.extent_in_plane(Vec3::Z * 1.2, Vec3::X, Vec3::Y), None);
    }

    #[test]
    fn a_sphere_has_its_volume() {
        let grid = grid();
        let values = sphere_values(&grid);
        let field = Field::new(grid, &values).unwrap();
        let exact = 4.0 / 3.0 * std::f32::consts::PI;
        let volume = field.volume();
        assert!(
            (volume - exact).abs() < exact * 0.005,
            "{volume} against {exact}"
        );
    }

    #[test]
    fn the_normal_points_out_of_the_solid() {
        let grid = grid();
        let values = sphere_values(&grid);
        let field = Field::new(grid, &values).unwrap();
        let point = Vec3::new(0.3, -0.5, 0.6).normalize();
        let normal = field.normal(point).unwrap();
        assert!(normal.abs_diff_eq(point, 0.02), "{normal}");
    }

    #[test]
    fn a_field_holds_one_value_per_voxel() {
        assert!(Field::new(grid(), &[0.0; 3]).is_none());
    }

    #[test]
    fn sampling_matches_the_field_between_voxels() {
        let grid = grid();
        let values = sphere_values(&grid);
        let field = Field::new(grid, &values).unwrap();
        // Samples are exact at a voxel's centre. Between centres they are close wherever the
        // field is smooth, which excludes the sphere's own centre, where the distance comes to a
        // point. Outside the grid they keep the value at its edge.
        let centre = grid.voxel_center(UVec3::new(10, 20, 30));
        assert!((field.sample(centre) - (centre.length() - 1.0)).abs() < 1e-6);
        for p in [
            Vec3::new(0.1, 0.2, -0.3),
            Vec3::new(0.3, -0.7, 0.2),
            Vec3::new(0.95, 0.0, 0.0),
        ] {
            assert!((field.sample(p) - (p.length() - 1.0)).abs() < 0.01, "{p}");
        }
        let edge = grid.voxel_center(UVec3::new(47, 24, 24));
        let past = Vec3::new(10.0, edge.y, edge.z);
        assert!((field.sample(past) - field.sample(edge)).abs() < 1e-6);
    }

    #[test]
    fn the_extent_reaches_the_surface_between_voxels() {
        let grid = grid();
        let values = sphere_values(&grid);
        let field = Field::new(grid, &values).unwrap();
        let extent = field.extent(&everywhere()).unwrap();
        let tolerance = grid.voxel_size * 0.1;
        assert!(
            extent.min.abs_diff_eq(Vec3::splat(-1.0), tolerance),
            "{extent:?}"
        );
        assert!(
            extent.max.abs_diff_eq(Vec3::splat(1.0), tolerance),
            "{extent:?}"
        );
    }

    #[test]
    fn the_extent_within_a_region_is_of_the_solid_there() {
        let grid = grid();
        let values = sphere_values(&grid);
        let field = Field::new(grid, &values).unwrap();
        // The part of the sphere above y = 0.5 is a cap whose base has a radius of 0.866.
        let region = Aabb::new(
            Vec3::new(f32::NEG_INFINITY, 0.5, f32::NEG_INFINITY),
            Vec3::splat(f32::INFINITY),
        );
        let cap = field.extent(&region).unwrap();
        let tolerance = grid.voxel_size;
        assert!((cap.min.y - 0.5).abs() <= tolerance && (cap.max.y - 1.0).abs() <= tolerance);
        assert!((cap.max.x - 0.75f32.sqrt()).abs() <= tolerance, "{cap:?}");
        let nothing = Aabb::new(Vec3::splat(1.5), Vec3::splat(2.0));
        assert!(field.extent(&nothing).is_none());
    }

    #[test]
    fn a_ray_meets_the_surface_where_it_is() {
        let grid = grid();
        let values = sphere_values(&grid);
        let field = Field::new(grid, &values).unwrap();
        // Straight down from far above, the ray enters the grid's top, then goes into the sphere
        // and out again.
        let down = field.ray(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y);
        assert_eq!(down.len(), 2, "{down:?}");
        assert!(down[0].point.abs_diff_eq(Vec3::Y, 1e-3), "{down:?}");
        assert!((down[0].distance - 4.0).abs() < 1e-3 && down[0].entering);
        assert!(down[1].point.abs_diff_eq(Vec3::NEG_Y, 1e-3) && !down[1].entering);
        // A ray from inside leaves the sphere once and meets nothing after that.
        let out = field.ray(Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0));
        assert_eq!(out.len(), 1, "{out:?}");
        assert!((out[0].point.length() - 1.0).abs() < 1e-3 && !out[0].entering);
        // A ray that passes beside the grid, or points away from it, meets nothing.
        assert!(field.ray(Vec3::new(0.0, 5.0, 0.0), Vec3::X).is_empty());
        assert!(field.ray(Vec3::new(0.0, 5.0, 0.0), Vec3::Y).is_empty());
        assert!(field.ray(Vec3::ZERO, Vec3::ZERO).is_empty());
    }

    /// A ray through a hollow sphere crosses both walls, so the thickness of the walls can be
    /// read from the distances.
    #[test]
    fn a_ray_through_a_hollow_crosses_each_wall_twice() {
        let grid = grid();
        let values: Vec<f32> = sphere_values(&grid)
            .into_iter()
            .map(|d| d.max(-d - 0.25))
            .collect();
        let field = Field::new(grid, &values).unwrap();
        let hits = field.ray(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y);
        let heights: Vec<f32> = hits.iter().map(|hit| hit.point.y).collect();
        let entering: Vec<bool> = hits.iter().map(|hit| hit.entering).collect();
        assert_eq!(entering, [true, false, true, false], "{hits:?}");
        for (height, expected) in heights.iter().zip([1.0, 0.75, -0.75, -1.0]) {
            assert!((height - expected).abs() < 1e-3, "{heights:?}");
        }
        assert!((hits[1].distance - hits[0].distance - 0.25).abs() < 1e-3);
    }

    /// The result of [`Field::extent_in_plane`], worked out from every sample and the samples
    /// around it.
    fn extent_from_every_sample(
        field: &Field,
        point: Vec3,
        u: Vec3,
        v: Vec3,
    ) -> Option<(Vec2, Vec2)> {
        let h = field.grid.voxel_size;
        let bounds = field.grid.bounds();
        // Reaches far enough each way to cross the whole grid, whichever way the plane faces.
        let reach = (bounds.max - bounds.min).length() / 2.0 + (point - bounds.center()).length();
        let count = (reach / h).ceil() as i32;
        let at = |i: i32, j: i32| Vec2::new(i as f32, j as f32) * h;
        let value = |i: i32, j: i32| {
            let p = point + u * (i as f32 * h) + v * (j as f32 * h);
            (p.cmpge(bounds.min).all() && p.cmple(bounds.max).all()).then(|| field.sample(p))
        };
        let (mut min, mut max) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
        for j in -count..=count {
            for i in -count..=count {
                let Some(inside) = value(i, j).filter(|&value| value < 0.0) else {
                    continue;
                };
                min = min.min(at(i, j));
                max = max.max(at(i, j));
                for (di, dj) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let Some(outside) = value(i + di, j + dj).filter(|&value| value >= 0.0) else {
                        continue;
                    };
                    let t = inside / (inside - outside);
                    let crossing = at(i, j) + Vec2::new(di as f32, dj as f32) * (t * h);
                    min = min.min(crossing);
                    max = max.max(crossing);
                }
            }
        }
        (min.x <= max.x).then_some((min, max))
    }

    #[test]
    fn a_planes_extent_is_that_of_all_its_samples() {
        let grid = SdfGrid {
            min: Vec3::new(-1.3, -1.2, -1.1),
            voxel_size: 0.05,
            resolution: UVec3::new(53, 48, 45),
        };
        // A ball with a hole through it, and a separate small ball.
        let values: Vec<f32> = (grid.indices())
            .map(|index| {
                let p = grid.voxel_center(index);
                let ball = (p.length() - 0.8).max(0.3 - p.truncate().length());
                ball.min(p.distance(Vec3::new(0.95, 0.9, 0.8)) - 0.12)
            })
            .collect();
        let dense = Field::new(grid, &values).unwrap();
        let sparse = SparseField::from_dense(&dense);
        let leaked = sparse.clone().leaked(true);
        let mut found = 0;
        for normal in [Vec3::X, Vec3::Z, Vec3::new(1.0, 2.0, -0.5), Vec3::ONE] {
            let normal = normal.normalize();
            let u = normal.any_orthonormal_vector();
            let v = normal.cross(u);
            for offset in -12..=12 {
                let point = normal * (offset as f32 * 0.11);
                for field in [dense, Field::sparse(&sparse), Field::sparse(&leaked)] {
                    let expected = extent_from_every_sample(&field, point, u, v);
                    let extent = field.extent_in_plane(point, u, v);
                    let alike = match (extent, expected) {
                        (Some((min, max)), Some((low, high))) => {
                            min.abs_diff_eq(low, 1e-5) && max.abs_diff_eq(high, 1e-5)
                        }
                        (extent, expected) => extent == expected,
                    };
                    assert!(alike, "{normal} {offset}: {extent:?}, not {expected:?}");
                    found += usize::from(extent.is_some());
                }
            }
        }
        assert!(found > 100, "{found} planes cross the solid");
    }
}

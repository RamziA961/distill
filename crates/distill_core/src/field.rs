//! Questions about a field sampled on a grid: how far the solid reaches, where a ray
//! meets the surface, and the field's value at a point. They answer measurements of a model
//! as a pipeline leaves it, from the voxels alone.

use glam::{IVec3, UVec3, Vec2, Vec3};

use crate::{
    geometry::Aabb,
    grid::SdfGrid,
    sparse::{BRICK, SparseField, box_indices},
};

/// A field's values on a grid, negative inside: one per voxel, or a [`SparseField`]'s
/// bricks near the surface and its coarse grid elsewhere. Both answer the same questions;
/// see [`SparseField`] for where a sparse field's answers differ from the dense one's.
#[derive(Clone, Copy, Debug)]
pub struct Field<'a> {
    pub grid: SdfGrid,
    values: Values<'a>,
}

#[derive(Clone, Copy, Debug)]
enum Values<'a> {
    /// One per voxel, in the grid's storage order.
    Dense(&'a [f32]),
    Sparse(&'a SparseField),
}

/// Where a ray crosses the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub point: Vec3,
    /// How far along the ray, from its origin.
    pub distance: f32,
    /// Whether the ray passes from outside to inside there; false when it starts inside
    /// and is leaving.
    pub entering: bool,
}

/// How finely a ray is stepped along, in voxels: fine enough not to step over a wall two
/// voxels thick.
const RAY_STEP_VOXELS: f32 = 0.5;

/// Halvings that place a crossing once a step has found it: far below a voxel.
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

/// A box of voxels or cells, from `first` to `last`, both in it.
#[derive(Clone, Copy)]
struct IndexBox {
    first: UVec3,
    last: UVec3,
}

impl IndexBox {
    /// Every index in the box, x fastest.
    fn iter(self) -> impl Iterator<Item = UVec3> {
        box_indices(self.last - self.first + 1).map(move |index| self.first + index)
    }
}

impl<'a> Field<'a> {
    /// The field `values` holds on `grid`, or `None` if it does not hold one per voxel.
    pub fn new(grid: SdfGrid, values: &'a [f32]) -> Option<Self> {
        (values.len() == grid.voxel_count()).then_some(Self {
            grid,
            values: Values::Dense(values),
        })
    }

    /// The field `sparse` holds.
    pub fn sparse(sparse: &'a SparseField) -> Self {
        Self {
            grid: sparse.grid(),
            values: Values::Sparse(sparse),
        }
    }

    /// The sparse field, if a cell without a brick may be taken as of one sign: a reader
    /// that crosses such cells whole reads a dense field, or one that leaked, voxel by
    /// voxel instead.
    pub(crate) fn by_cells(&self) -> Option<&'a SparseField> {
        match self.values {
            Values::Sparse(sparse) if sparse.one_sign_without_bricks() => Some(sparse),
            _ => None,
        }
    }

    /// The values the field is made of: every voxel's for a dense field; a sparse one's
    /// coarse corners and bricks. Every value [`Self::at`] gives lies between the least and
    /// the greatest of them, as one away from the bricks is its corners interpolated, and
    /// they are many fewer than the voxels.
    pub fn values_held(&self) -> Box<dyn Iterator<Item = f32> + '_> {
        match self.values {
            Values::Dense(values) => Box::new(values.iter().copied()),
            Values::Sparse(sparse) => {
                Box::new(sparse.coarse().iter().chain(sparse.bricks()).copied())
            }
        }
    }

    /// The field at voxel `index`'s centre.
    pub fn at(&self, index: UVec3) -> f32 {
        match self.values {
            Values::Dense(values) => values[self.grid.linear_index(index)],
            Values::Sparse(sparse) => sparse.at(index),
        }
    }

    /// The cubes of eight neighbouring voxels, each by its lowest, that the surface may
    /// pass through: every one of the grid's; of a sparse field's, those in cells with
    /// bricks, unless it leaked. A cube's voxels all lie in one cell's brick, and a cell
    /// without one has no change of sign across it or to the voxels past it its brick
    /// would hold.
    pub(crate) fn cells_that_may_cross(&self) -> Box<dyn Iterator<Item = UVec3> + '_> {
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

    /// Whether voxel `index`'s centre is in the solid: whether [`Self::at`] is negative there,
    /// found without it where the voxel's cell is on one side of the surface.
    pub fn is_solid(&self, index: UVec3) -> bool {
        let known = (self.by_cells()).and_then(|sparse| sparse.side_between(index, index));
        known.unwrap_or_else(|| self.at(index) < 0.0)
    }

    /// The field at voxel `index` and the seven after it along the axes, bit 0 of each one's
    /// place standing for +x, bit 1 for +y and bit 2 for +z.
    pub(crate) fn cube(&self, index: UVec3) -> [f32; 8] {
        match self.values {
            Values::Dense(_) => std::array::from_fn(|i| {
                let i = i as u32;
                self.at(index + UVec3::new(i & 1, (i >> 1) & 1, (i >> 2) & 1))
            }),
            Values::Sparse(sparse) => sparse.cube(index),
        }
    }

    /// The field at `p`, interpolated between voxel centres; outside the grid, the value at
    /// its nearest edge. The same as the scripts' `sample_sdf`.
    pub fn sample(&self, p: Vec3) -> f32 {
        let g = (p - self.grid.min) / self.grid.voxel_size - 0.5;
        trilinear(self.grid.resolution, g, |index| self.at(index))
    }

    /// The direction the field rises fastest at `p`, by central differences a voxel apart:
    /// out of the solid, square to the surface near it. `None` where the field is flat.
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

    /// The solid's volume: each voxel counts in full when its centre is half a voxel or
    /// more inside, not at all half a voxel or more outside, and in part between, as the
    /// surface crosses it. Exact for a flat surface through a voxel square to an axis.
    pub fn volume(&self) -> f32 {
        let h = self.grid.voxel_size;
        let filled = match self.values {
            Values::Dense(values) => values.iter().map(|&value| filled(value, h)).sum(),
            Values::Sparse(sparse) => sparse.filled(),
        };
        (filled * f64::from(h).powi(3)) as f32
    }

    /// Whether `p` is in the solid: whether [`Self::sample`] is negative there, found without
    /// it where every voxel it would read is in cells on one side of the surface.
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

    /// The rectangle around the solid where the plane through `point` spanned by the unit,
    /// square axes `u` and `v` crosses it, as its corners along them from `point`. The plane
    /// is sampled a voxel apart within the grid, and the rectangle reaches to where the
    /// surface crosses between a sample inside and one outside, found by interpolating
    /// between the two. `None` when no sample is inside.
    pub fn extent_in_plane(&self, point: Vec3, u: Vec3, v: Vec3) -> Option<(Vec2, Vec2)> {
        let h = self.grid.voxel_size;
        let bounds = self.grid.bounds();
        // Far enough either way to cross the whole grid, whichever way the plane faces.
        let reach = (bounds.max - bounds.min).length() / 2.0 + (point - bounds.center()).length();
        let count = (reach / h).ceil() as i32;
        let at = |i: i32, j: i32| {
            let p = point + u * (i as f32 * h) + v * (j as f32 * h);
            (p.cmpge(bounds.min).all() && p.cmple(bounds.max).all()).then_some(p)
        };
        let inside = |i: i32, j: i32| at(i, j).is_some_and(|p| self.is_inside(p));

        // In from each side to the first line of samples with one inside.
        let mut all = -count..=count;
        let column = |i: &i32| (-count..=count).any(|j| inside(*i, j));
        let left = all.clone().find(column)?;
        let right = all.clone().rev().find(column)?;
        let row = |j: &i32| (left..=right).any(|i| inside(i, *j));
        let low = all.clone().find(row)?;
        let high = all.rfind(row)?;

        // How far past sample `(i, j)`, if it is inside, the surface is towards the next one
        // that way. The lines further in reach no further than the first does.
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

    /// The box around the solid within `region`: every voxel centre inside it, and every
    /// point where the surface crosses between such a voxel and an outside neighbour, found
    /// by interpolating between the two. `None` when no voxel centre in `region` is inside.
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

    /// `found` grown by the centre of `voxel`, if inside, and by where the surface crosses
    /// to each neighbour outside, within `region`.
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

    /// [`Field::extent`] of a sparse field, whose cells without a brick are wholly inside or
    /// out. Inside ones first add their voxels' centres as a box; then each cell that is not
    /// wholly outside is visited voxel by voxel, unless what it could add, its centres and
    /// the crossings within a voxel of them, is already found: inside cells are visited only
    /// at the edge of what is found.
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

    /// How far from `p` along the unit `direction` the field is sampled from voxels of one
    /// sign, so no sample there shows the surface: within a sparse field's cell without a
    /// brick, whose voxels, and the first layer past it, are all a band's width or more
    /// from the surface on one side. A sample at `p` reads the cube of voxels from the one
    /// at its floor; the distance runs to where that voxel leaves the cell. `None` for a
    /// dense field or one that leaked, in a cell with a brick, or where the cube is cut by
    /// the grid's edge.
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
        // The cube's lowest voxel runs over the cell's, to the grid's last but one.
        let low = (cell * BRICK).as_vec3();
        let high = ((cell * BRICK).as_vec3() + (BRICK - 1) as f32).min(most);
        // Where a sample's floor leaves those voxels, in space.
        let from = self.grid.min + (low + 0.5) * h;
        let to = self.grid.min + (high + 1.5) * h;
        let leave = Vec3::select(direction.cmpgt(Vec3::ZERO), to, from);
        // Along an axis the ray does not move along, it never leaves.
        let along = (leave - p) / direction;
        let along = Vec3::select(direction.cmpeq(Vec3::ZERO), Vec3::INFINITY, along);
        let distance = along.min_element();
        (distance > 0.0).then_some(distance)
    }

    /// Every place the ray from `origin` along `direction` crosses the surface within the
    /// grid, nearest first, so they alternate between entering and leaving the solid.
    /// `direction` need not be a unit vector; a zero one meets nothing.
    pub fn ray(&self, origin: Vec3, direction: Vec3) -> Vec<Hit> {
        self.hits(origin, direction).collect()
    }

    /// The places [`Self::ray`] gives, found one at a time as they are asked for, so a
    /// caller that wants the first of some kind stops walking the ray there.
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
        // Where the ray is within the grid, by the slab method.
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

/// Where a ray crosses a field's surface, nearest first: see [`Field::hits`]. Samples are a
/// step apart from where the ray enters the grid, each placed from its count rather than
/// added up, so a sparse field skipping some samples finds what a dense one does.
pub struct Hits<'a> {
    field: Field<'a>,
    origin: Vec3,
    /// Unit length; zero for a ray that meets nothing.
    direction: Vec3,
    /// Where the ray enters and leaves the grid.
    enter: f32,
    exit: f32,
    /// The count of the last sample, where it is, and the field there.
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
            // Across a cell without a brick, which has one sign throughout: on to its last
            // sample, the samples between it and there sharing its sign.
            if let Some(uniform) = self
                .field
                .uniform_along(self.origin + self.direction * t, self.direction)
            {
                let last = ((t + uniform - self.enter) / self.step()).floor() as u32;
                // The last sample strictly before the cell ends, as rounding may place one
                // on its edge.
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

/// The values `value` gives on a grid of `resolution` interpolated at `g`, in units of the
/// grid's spacing from its first value; past the grid, the value at its nearest edge.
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

/// How much of a voxel holding `value` is solid, as [`Field::volume`] counts it.
pub(crate) fn filled(value: f32, voxel_size: f32) -> f64 {
    f64::from((0.5 - value / voxel_size).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit sphere's exact distance, on a grid reaching a little past it.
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
        // Through the centre, a circle of radius 1; at 0.6 off it, of radius 0.8.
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
        // Tilted, the same.
        let (u, v) = (Vec3::new(1.0, 0.0, 1.0).normalize(), Vec3::Y);
        let (min, max) = field.extent_in_plane(Vec3::ZERO, u, v).unwrap();
        assert!(min.abs_diff_eq(Vec2::splat(-1.0), 0.02), "{min}");
        assert!(max.abs_diff_eq(Vec2::splat(1.0), 0.02), "{max}");
        // Past it, nothing.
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
        // Exact on a voxel centre, close between them where the field is smooth (not at
        // the sphere's centre, where the distance comes to a point), and held at the edge
        // outside.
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
        // Above y = 0.5 the sphere is a cap, 0.866 in radius at its base.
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
        // From far above, straight down: through the grid's top, into the sphere and out.
        let down = field.ray(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y);
        assert_eq!(down.len(), 2, "{down:?}");
        assert!(down[0].point.abs_diff_eq(Vec3::Y, 1e-3), "{down:?}");
        assert!((down[0].distance - 4.0).abs() < 1e-3 && down[0].entering);
        assert!(down[1].point.abs_diff_eq(Vec3::NEG_Y, 1e-3) && !down[1].entering);
        // From inside, out: leaving, and nothing after.
        let out = field.ray(Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0));
        assert_eq!(out.len(), 1, "{out:?}");
        assert!((out[0].point.length() - 1.0).abs() < 1e-3 && !out[0].entering);
        // Past it, and away from the grid: nothing.
        assert!(field.ray(Vec3::new(0.0, 5.0, 0.0), Vec3::X).is_empty());
        assert!(field.ray(Vec3::new(0.0, 5.0, 0.0), Vec3::Y).is_empty());
        assert!(field.ray(Vec3::ZERO, Vec3::ZERO).is_empty());
    }

    /// Through a hollow sphere, a ray crosses both walls, so their thickness reads off the
    /// distances.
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

    /// [`Field::extent_in_plane`] worked out from every sample and those around it.
    fn extent_from_every_sample(
        field: &Field,
        point: Vec3,
        u: Vec3,
        v: Vec3,
    ) -> Option<(Vec2, Vec2)> {
        let h = field.grid.voxel_size;
        let bounds = field.grid.bounds();
        // Far enough either way to cross the whole grid, whichever way the plane faces.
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
        // A ball with a hole through it, and a small one apart from it.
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

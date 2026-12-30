//! Where the voxels of a field are.

use glam::{IVec3, UVec3, Vec3};

use crate::{geometry::Aabb, sparse::BRICK};

/// Where the voxels of a field are: a box of small cubes, in the space of the model.
///
/// It has `resolution.x × resolution.y × resolution.z` voxels, each `voxel_size` wide, and starts
/// at `min`. The field's value for a voxel is that at the voxel's centre. The values are stored one
/// row along x after another: voxel `(x, y, z)` is at index
/// `x + y * resolution.x + z * resolution.x * resolution.y`.
///
/// Smaller voxels show finer detail, but take more memory and time. [`Self::fit`] chooses them to
/// suit a model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SdfGrid {
    /// The lowest corner of the grid.
    pub min: Vec3,
    /// The length of a voxel's sides.
    pub voxel_size: f32,
    /// The number of voxels along each axis.
    pub resolution: UVec3,
}

/// The most voxels a grid can have along any axis. This is twice the finest detail that the app
/// offers, so a model that is up to about twice as long as it is wide gets all of that detail.
/// Whether a GPU can hold a grid depends on more than this, and is checked for each one.
pub const MAX_AXIS_VOXELS: u32 = 4096;

/// Why an [`SdfGrid`] could not be fitted.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum GridError {
    /// The margin leaves no voxels for the bounds.
    #[error("a margin of {margin} voxels on each side does not fit a resolution of {resolution}")]
    MarginTooLarge { resolution: u32, margin: u32 },
    /// The bounds are empty, a single point, or not finite.
    #[error("cannot fit a grid to bounds {0:?}")]
    DegenerateBounds(Aabb),
}

impl SdfGrid {
    /// The finest grid that fits around `bounds`, centred on them, with a margin on every side.
    /// It has at most about `resolution`³ voxels, and at most [`MAX_AXIS_VOXELS`] along any
    /// axis.
    ///
    /// The margin has the same width on every side. That width is `margin` voxels of a cube of
    /// `resolution`³ voxels fitted to `bounds`, so for cubic bounds the grid is that cube. For
    /// other bounds, the voxels are spent on the box that the bounds fill instead of on a cube
    /// around their longest side. A long, flat or thin model therefore gets smaller voxels.
    pub fn fit(bounds: &Aabb, resolution: u32, margin: u32) -> Result<Self, GridError> {
        let inner = resolution.saturating_sub(2 * margin);
        if inner == 0 {
            return Err(GridError::MarginTooLarge { resolution, margin });
        }

        let longest = bounds.extent().max_element();
        if bounds.is_empty() || !longest.is_finite() || longest <= 0.0 {
            return Err(GridError::DegenerateBounds(*bounds));
        }

        // Pad the box first, then share `resolution`³ cubic voxels out over its volume.
        let pad = longest * margin as f32 / inner as f32;
        debug_assert_eq!(Self::margin_width(bounds, resolution, margin), Some(pad));
        let padded = bounds.extent() + Vec3::splat(2.0 * pad);
        let budget = (resolution as f64).powi(3);
        let volume = padded.as_dvec3().element_product();
        let mut voxel_size =
            ((volume / budget).cbrt() as f32).max(padded.max_element() / MAX_AXIS_VOXELS as f32);
        let counts = |voxel_size: f32| (padded / voxel_size).ceil().as_uvec3().max(UVec3::ONE);
        // Rounding each axis up can exceed the budget, so grow the voxels until it does not.
        while counts(voxel_size).as_dvec3().element_product() > budget {
            voxel_size *= 1.001;
        }
        let resolution = counts(voxel_size);
        Ok(Self {
            min: bounds.center() - resolution.as_vec3() * voxel_size * 0.5,
            voxel_size,
            resolution,
        })
    }

    /// This grid, extended by at least `low` and `high` on each side, in model units. It grows
    /// by whole cells of [`BRICK`] voxels, so its existing voxels and cells stay where they
    /// were, and whatever was sampled in them is still valid on the larger grid.
    pub fn grown(&self, low: Vec3, high: Vec3) -> Self {
        let cell = BRICK as f32 * self.voxel_size;
        let cells = |room: Vec3| (room.max(Vec3::ZERO) / cell).ceil().as_uvec3();
        let (low, high) = (cells(low), cells(high));
        Self {
            min: self.min - low.as_vec3() * cell,
            voxel_size: self.voxel_size,
            resolution: self.resolution + (low + high) * BRICK,
        }
    }

    /// How this grid's cells of [`BRICK`] voxels line up with those of `other`: `cell` in this
    /// grid is `cell + offset` in `other`. The result is `None` if the two grids' voxels differ
    /// in size, or do not lie in the same places.
    pub fn cells_from(&self, other: &Self) -> Option<IVec3> {
        if self.voxel_size != other.voxel_size {
            return None;
        }
        let cells = (self.min - other.min) / (BRICK as f32 * self.voxel_size);
        let whole = cells.round();
        // Rounding can move the grids slightly apart. A hundredth of a voxel is too little to
        // change any value by more than that.
        let apart = (cells - whole).abs().max_element() * BRICK as f32;
        (apart < 0.01).then(|| whole.as_ivec3())
    }

    /// The width of the margin that [`Self::fit`] leaves on every side of `bounds`, given the
    /// same arguments, or `None` where it cannot fit a grid. Along some axes, the grid may reach
    /// a little further, because its size is rounded to whole voxels.
    pub fn margin_width(bounds: &Aabb, resolution: u32, margin: u32) -> Option<f32> {
        let inner = resolution.saturating_sub(2 * margin);
        let longest = bounds.extent().max_element();
        (inner > 0 && longest.is_finite() && longest > 0.0)
            .then_some(longest * margin as f32 / inner as f32)
    }

    /// The grid's size along each axis.
    pub fn extent(&self) -> Vec3 {
        self.resolution.as_vec3() * self.voxel_size
    }

    /// The box that the grid fills.
    pub fn bounds(&self) -> Aabb {
        Aabb::new(self.min, self.min + self.extent())
    }

    /// The number of voxels in the whole grid.
    pub fn voxel_count(&self) -> usize {
        self.resolution.as_usizevec3().element_product()
    }

    /// The point where voxel `index` is sampled.
    pub fn voxel_center(&self, index: UVec3) -> Vec3 {
        self.min + (index.as_vec3() + 0.5) * self.voxel_size
    }

    /// Every voxel's index, in storage order.
    pub fn indices(&self) -> impl Iterator<Item = UVec3> + use<> {
        let n = self.resolution;
        (0..n.z).flat_map(move |z| {
            (0..n.y).flat_map(move |y| (0..n.x).map(move |x| UVec3::new(x, y, z)))
        })
    }

    /// The position of voxel `index` in the grid's storage.
    pub fn linear_index(&self, index: UVec3) -> usize {
        let [nx, ny, _] = self.resolution.to_array().map(|n| n as usize);
        index.x as usize + index.y as usize * nx + index.z as usize * nx * ny
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_to_a_cube_is_the_cube_with_the_margin() {
        let bounds = Aabb::new(Vec3::splat(-1.0), Vec3::splat(3.0));
        let grid = SdfGrid::fit(&bounds, 64, 4).unwrap();

        // 4 units over 64 - 2 * 4 voxels.
        assert!((grid.voxel_size - 4.0 / 56.0).abs() < 1e-5);
        assert_eq!(grid.resolution, UVec3::splat(64));
        assert!(grid.bounds().center().abs_diff_eq(bounds.center(), 1e-5));
        let gap = bounds.min - grid.min;
        assert!(gap.abs_diff_eq(Vec3::splat(4.0 * grid.voxel_size), 1e-4));
    }

    #[test]
    fn fit_to_a_box_spends_the_voxels_on_the_box() {
        let bounds = Aabb::new(Vec3::new(-1.0, 0.0, 2.0), Vec3::new(3.0, 1.0, 3.0));
        let grid = SdfGrid::fit(&bounds, 64, 4).unwrap();
        let cube = 4.0 / 56.0;

        assert!(grid.voxel_size < cube / 2.0, "voxels {}", grid.voxel_size);
        assert!(grid.voxel_count() <= 64usize.pow(3));
        assert!(grid.bounds().center().abs_diff_eq(bounds.center(), 1e-5));
        // Every side has the cube's margin, in model units.
        let gap = (bounds.min - grid.min)
            .min_element()
            .min((grid.bounds().max - bounds.max).min_element());
        assert!(gap >= 4.0 * cube - 1e-5, "a gap of {gap}");
        assert!(grid.resolution.x > grid.resolution.y);
    }

    #[test]
    fn a_long_box_gets_all_the_detail() {
        let long = Aabb::new(Vec3::ZERO, Vec3::new(2.0, 1.0, 1.0));
        let grid = SdfGrid::fit(&long, 2048, 8).unwrap();
        let voxels = grid.resolution.as_dvec3().element_product();
        assert!(voxels.cbrt() > 2000.0, "{}", grid.resolution);
    }

    #[test]
    fn no_axis_has_too_many_voxels() {
        let needle = Aabb::new(Vec3::ZERO, Vec3::new(1000.0, 0.001, 0.001));
        let grid = SdfGrid::fit(&needle, 256, 8).unwrap();
        assert!(grid.resolution.max_element() <= MAX_AXIS_VOXELS);
        assert!(grid.bounds().contains(&needle));
    }

    #[test]
    fn a_grown_grid_keeps_its_voxels_where_they_were() {
        let bounds = Aabb::new(Vec3::splat(-1.0), Vec3::new(2.0, 1.0, 1.0));
        let grid = SdfGrid::fit(&bounds, 100, 4).unwrap();
        let (low, high) = (Vec3::new(0.3, 0.0, 1.7), Vec3::new(0.0, 0.01, 2.0));
        let grown = grid.grown(low, high);
        assert_eq!(grown.voxel_size, grid.voxel_size);
        assert!((grid.min - grown.min).cmpge(low - 1e-5).all());
        let gap = grown.bounds().max - grid.bounds().max;
        assert!(gap.cmpge(high - 1e-5).all(), "{gap}");
        let offset = grown.cells_from(&grid).unwrap();
        let voxel = UVec3::new(3, 5, 7);
        let same = (voxel.as_ivec3() - offset * BRICK as i32).as_uvec3();
        assert!(
            grown
                .voxel_center(same)
                .abs_diff_eq(grid.voxel_center(voxel), 1e-5)
        );
        assert_eq!(grid.grown(Vec3::ZERO, Vec3::ZERO), grid);

        let coarser = SdfGrid::fit(&bounds, 90, 4).unwrap();
        assert_eq!(coarser.cells_from(&grid), None);
        let mut apart = grid;
        apart.min.x += 0.5 * grid.voxel_size;
        assert_eq!(apart.cells_from(&grid), None);
    }

    #[test]
    fn flat_bounds_are_fine() {
        let bounds = Aabb::new(Vec3::ZERO, Vec3::new(1.0, 1.0, 0.0));
        assert!(SdfGrid::fit(&bounds, 16, 2).is_ok());
    }

    #[test]
    fn degenerate_inputs_are_errors() {
        let point = Aabb::new(Vec3::ONE, Vec3::ONE);
        assert_eq!(
            SdfGrid::fit(&point, 16, 2),
            Err(GridError::DegenerateBounds(point))
        );
        assert!(SdfGrid::fit(&Aabb::EMPTY, 16, 2).is_err());
        let unit = Aabb::new(Vec3::ZERO, Vec3::ONE);
        assert_eq!(
            SdfGrid::fit(&unit, 8, 4),
            Err(GridError::MarginTooLarge {
                resolution: 8,
                margin: 4
            })
        );
    }

    #[test]
    fn voxel_centers_tile_the_grid() {
        let grid = SdfGrid {
            min: Vec3::splat(-1.0),
            voxel_size: 0.5,
            resolution: UVec3::new(4, 5, 6),
        };
        assert_eq!(grid.voxel_center(UVec3::ZERO), Vec3::splat(-0.75));
        assert_eq!(
            grid.voxel_center(UVec3::new(3, 4, 5)),
            Vec3::new(0.75, 1.25, 1.75)
        );
        assert_eq!(grid.linear_index(UVec3::new(1, 2, 3)), 1 + 2 * 4 + 3 * 20);
        assert_eq!(
            grid.linear_index(UVec3::new(3, 4, 5)),
            grid.voxel_count() - 1
        );
    }
}

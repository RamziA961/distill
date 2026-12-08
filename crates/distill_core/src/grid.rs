//! The region of space an SDF is sampled over.

use std::fmt;

use glam::{UVec3, Vec3};

use crate::geometry::Aabb;

/// A cube of `resolution`³ cubic voxels, each `voxel_size` wide, starting at `min`.
///
/// Voxel `(x, y, z)` holds the field's value at its center and is stored at index
/// `x + y * resolution + z * resolution²`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SdfGrid {
    pub min: Vec3,
    pub voxel_size: f32,
    pub resolution: u32,
}

/// Why an [`SdfGrid`] could not be fitted.
#[derive(Clone, Debug, PartialEq)]
pub enum GridError {
    /// The margin leaves no voxels for the bounds.
    MarginTooLarge { resolution: u32, margin: u32 },
    /// The bounds are empty, a single point, or not finite.
    DegenerateBounds(Aabb),
}

impl fmt::Display for GridError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MarginTooLarge { resolution, margin } => write!(
                f,
                "a margin of {margin} voxels on each side does not fit a resolution of {resolution}"
            ),
            Self::DegenerateBounds(bounds) => {
                write!(f, "cannot fit a grid to bounds {bounds:?}")
            }
        }
    }
}

impl std::error::Error for GridError {}

impl SdfGrid {
    /// The grid of the given resolution centered on `bounds`, with at least `margin`
    /// voxels between `bounds` and each face of the grid along its longest axis.
    pub fn fit(bounds: &Aabb, resolution: u32, margin: u32) -> Result<Self, GridError> {
        let inner = resolution.saturating_sub(2 * margin);
        if inner == 0 {
            return Err(GridError::MarginTooLarge { resolution, margin });
        }

        let longest = bounds.extent().max_element();
        if bounds.is_empty() || !longest.is_finite() || longest <= 0.0 {
            return Err(GridError::DegenerateBounds(*bounds));
        }

        let voxel_size = longest / inner as f32;
        let side = voxel_size * resolution as f32;
        Ok(Self {
            min: bounds.center() - Vec3::splat(side * 0.5),
            voxel_size,
            resolution,
        })
    }

    /// Width of the whole grid.
    pub fn side(&self) -> f32 {
        self.voxel_size * self.resolution as f32
    }

    pub fn bounds(&self) -> Aabb {
        Aabb::new(self.min, self.min + Vec3::splat(self.side()))
    }

    pub fn voxel_count(&self) -> usize {
        (self.resolution as usize).pow(3)
    }

    /// Where voxel `index` is sampled.
    pub fn voxel_center(&self, index: UVec3) -> Vec3 {
        self.min + (index.as_vec3() + 0.5) * self.voxel_size
    }

    /// Position of voxel `index` in the grid's storage.
    pub fn linear_index(&self, index: UVec3) -> usize {
        let n = self.resolution as usize;
        index.x as usize + index.y as usize * n + index.z as usize * n * n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_is_a_centered_cube_with_the_margin_on_the_longest_axis() {
        let bounds = Aabb::new(Vec3::new(-1.0, 0.0, 2.0), Vec3::new(3.0, 1.0, 3.0));
        let grid = SdfGrid::fit(&bounds, 64, 4).unwrap();

        // 4 units over 64 - 2 * 4 voxels.
        assert_eq!(grid.voxel_size, 4.0 / 56.0);
        assert!(grid.bounds().center().abs_diff_eq(bounds.center(), 1e-5));
        let gap = bounds.min.x - grid.min.x;
        assert!((gap - 4.0 * grid.voxel_size).abs() < 1e-5);
        assert!(grid.bounds().contains(&bounds));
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
            resolution: 4,
        };
        assert_eq!(grid.voxel_center(UVec3::ZERO), Vec3::splat(-0.75));
        assert_eq!(grid.voxel_center(UVec3::splat(3)), Vec3::splat(0.75));
        assert_eq!(grid.linear_index(UVec3::new(1, 2, 3)), 1 + 2 * 4 + 3 * 16);
        assert_eq!(grid.linear_index(UVec3::splat(3)), grid.voxel_count() - 1);
    }
}

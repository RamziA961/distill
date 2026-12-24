//! The section: a plane through every preview, and where it lies in a grid.

use bevy::prelude::*;
use distill_core::SdfGrid;

/// A plane through every preview's grid. The part of the model on one side of it is cut
/// away, and the plane shows the field where it crosses the grid: blue inside, orange
/// outside, darker away from the surface, with a line every [`SECTION_CONTOUR_VOXELS`] voxels
/// of distance and a white line on the surface. One setting for every preview.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SectionView {
    pub enabled: bool,
    /// The way the plane faces, in the model's own space: a unit vector, along an axis or
    /// tilted any way.
    pub direction: Vec3,
    /// Cuts away the side `direction` points to, or the other side when set.
    pub flipped: bool,
    /// Where the plane crosses the grid along `direction`, from 0 where the plane first
    /// touches the grid to 1 where it last does. Along an axis, 0 is the grid's low side
    /// and 1 its high side.
    pub position: f32,
}

impl Default for SectionView {
    fn default() -> Self {
        Self {
            enabled: false,
            direction: Vec3::X,
            flipped: false,
            position: 0.5,
        }
    }
}

/// An axis of the model's own space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SectionAxis {
    #[default]
    X,
    Y,
    Z,
}

impl SectionView {
    /// The unit normal of the plane that points to the side cut away, in the model's space.
    pub fn cut_normal(&self) -> Vec3 {
        if self.flipped {
            -self.direction
        } else {
            self.direction
        }
    }

    /// The axis the plane is square to, if it is not tilted.
    pub fn axis(&self) -> Option<SectionAxis> {
        [SectionAxis::X, SectionAxis::Y, SectionAxis::Z]
            .into_iter()
            .find(|axis| self.direction.abs_diff_eq(axis.unit(), 1e-6))
    }

    /// A point on the plane, in the grid's space: the nearest to the grid's centre.
    pub fn point(&self, grid: &SdfGrid) -> Vec3 {
        let centre = grid.bounds().center();
        centre
            + self.direction
                * (self.position.clamp(0.0, 1.0) - 0.5)
                * extent(self.direction, grid.extent())
    }

    /// The position that puts the plane through `point`, in the grid's space, as it faces
    /// now; clamped to the grid.
    pub fn position_through(&self, grid: &SdfGrid, point: Vec3) -> f32 {
        let centre = grid.bounds().center();
        let across = extent(self.direction, grid.extent());
        (0.5 + (point - centre).dot(self.direction) / across).clamp(0.0, 1.0)
    }
}

/// How far a plane facing the unit vector `direction` travels across a grid of size `size`,
/// from first touching it to last.
fn extent(direction: Vec3, size: Vec3) -> f32 {
    direction.abs().dot(size)
}

impl SectionAxis {
    /// The unit vector along this axis.
    pub fn unit(self) -> Vec3 {
        match self {
            Self::X => Vec3::X,
            Self::Y => Vec3::Y,
            Self::Z => Vec3::Z,
        }
    }
}

/// Distance between the lines drawn on the section plane, in voxels.
pub const SECTION_CONTOUR_VOXELS: u32 = 8;

/// The section plane's colour inside the solid at the surface, in linear light. It darkens
/// away from the surface.
pub const SECTION_INSIDE_COLOR: [f32; 3] = [0.10, 0.30, 0.90];

/// The section plane's colour outside the solid at the surface, in linear light.
pub const SECTION_OUTSIDE_COLOR: [f32; 3] = [0.95, 0.45, 0.10];

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> SdfGrid {
        SdfGrid {
            min: Vec3::new(-1.0, -2.0, -3.0),
            voxel_size: 0.5,
            resolution: UVec3::new(8, 6, 10),
        }
    }

    fn facing(direction: Vec3, position: f32) -> SectionView {
        SectionView {
            enabled: true,
            direction,
            flipped: false,
            position,
        }
    }

    #[test]
    fn along_an_axis_the_position_runs_from_the_low_side_to_the_high() {
        let grid = grid();
        assert_eq!(facing(Vec3::Y, 0.0).point(&grid).y, grid.min.y);
        assert_eq!(
            facing(Vec3::Y, 0.25).point(&grid).y,
            grid.min.y + 0.25 * grid.extent().y
        );
        assert_eq!(
            facing(Vec3::Y, 1.0).point(&grid).y,
            grid.min.y + grid.extent().y
        );
    }

    #[test]
    fn a_tilted_plane_touches_the_grid_at_its_ends() {
        let grid = grid();
        let direction = Vec3::ONE.normalize();
        // At 0 the plane touches the grid's lowest corner, at 1 its highest.
        let low = facing(direction, 0.0).point(&grid);
        let high = facing(direction, 1.0).point(&grid);
        let far = grid.bounds().max;
        assert!((low - grid.min).dot(direction).abs() < 1e-5);
        assert!((high - far).dot(direction).abs() < 1e-5);
    }

    #[test]
    fn the_position_through_a_point_puts_the_plane_through_it() {
        let grid = grid();
        let section = facing(Vec3::new(1.0, 2.0, 0.5).normalize(), 0.0);
        let point = Vec3::new(0.5, -0.5, -1.0);
        let through = SectionView {
            position: section.position_through(&grid, point),
            ..section
        };
        assert!((through.point(&grid) - point).dot(section.direction).abs() < 1e-5);
    }

    #[test]
    fn only_an_untilted_plane_has_an_axis() {
        assert_eq!(facing(Vec3::Z, 0.5).axis(), Some(SectionAxis::Z));
        assert_eq!(facing(Vec3::ONE.normalize(), 0.5).axis(), None);
    }
}

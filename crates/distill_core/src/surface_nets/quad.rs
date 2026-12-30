//! Cuts the quads of a net into triangles.
//!
//! A quad belongs to an edge between two voxels, one in the solid and one outside. Its corners are
//! in the four cells around that edge, and need not lie in one plane. The two diagonals then give
//! different triangles, and with the wrong one, a triangle can fold back over its neighbour.
//!
//! The right one is found by joining each corner to both ends of the edge. This makes a shape around
//! the edge that no other quad's shape overlaps, as long as every corner is in its own cell. A
//! corner where this shape has a dent is a sign: the diagonal has to start there, because the other
//! one would pass outside the shape. This rule is from "Intersection-free dual contouring on uniform
//! grids: an approach based on convex/concave analysis" by Charlie C. L. Wang.
//!
//! Two corners next to each other can both have a dent, and then neither diagonal is right. The paper
//! adds a vertex on the edge for this. It is not done here, because at a sharp edge of the surface
//! that vertex lies in line with the others, and makes more thin triangles that fold.

use glam::{UVec3, Vec3};

use crate::{geometry::Triangle, grid::SdfGrid};

/// Four vertices around an edge between two voxels.
pub(super) struct Quad {
    /// The vertices, counter-clockwise seen from outside.
    pub corners: [u32; 4],
    /// The voxel in the solid.
    pub inside: UVec3,
    /// The voxel outside.
    pub outside: UVec3,
}

impl Quad {
    /// The two triangles of the quad, for vertices at `positions`.
    pub fn triangles(&self, grid: &SdfGrid, positions: &[Vec3]) -> [[u32; 3]; 2] {
        let [a, b, c, d] = self.corners;
        let at = self.corners.map(|corner| positions[corner as usize]);
        let inside = grid.voxel_center(self.inside);
        let outside = grid.voxel_center(self.outside);
        let has_dent = |corner: usize| {
            let (next, last) = (at[(corner + 1) % 4], at[(corner + 3) % 4]);
            is_behind(at[corner], Triangle::new(outside, last, next))
                || is_behind(at[corner], Triangle::new(inside, next, last))
        };
        let from_a_or_c = has_dent(0) || has_dent(2);
        if !from_a_or_c && (has_dent(1) || has_dent(3)) {
            [[a, b, d], [b, c, d]]
        } else {
            [[a, b, c], [a, c, d]]
        }
    }
}

/// Whether `point` is on the side that `triangle` faces away from.
fn is_behind(point: Vec3, triangle: Triangle) -> bool {
    (point - triangle.a).dot(triangle.area_normal()) < 0.0
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::*;
    use crate::geometry::Aabb;

    /// Seen from above, the first corner is behind the line between the two beside it, so the
    /// diagonal between those two would pass the wrong side of the edge, which is at 0 0.
    const DENTED: [Vec2; 4] = [
        Vec2::new(0.1, 0.1),
        Vec2::new(-0.1, 0.9),
        Vec2::new(-0.5, -0.5),
        Vec2::new(0.9, -0.1),
    ];

    #[test]
    fn the_diagonal_starts_at_the_corner_with_a_dent() {
        let grid = SdfGrid::fit(&Aabb::new(Vec3::ZERO, Vec3::splat(4.0)), 4, 1).unwrap();
        let (inside, outside) = (UVec3::ONE, UVec3::new(1, 1, 2));
        let middle = (grid.voxel_center(inside) + grid.voxel_center(outside)) / 2.0;
        let quad = Quad {
            corners: [0, 1, 2, 3],
            inside,
            outside,
        };
        for turns in 0..4 {
            let mut positions = DENTED.map(|corner| {
                let turned = (0..turns).fold(corner, |corner, _| corner.perp());
                middle + grid.voxel_size * turned.extend(0.0)
            });
            positions.rotate_right(turns);
            for triangle in quad.triangles(&grid, &positions) {
                assert!(triangle.contains(&(turns as u32)), "{turns}: {triangle:?}");
                let [a, b, c] = triangle.map(|corner| positions[corner as usize]);
                assert!(
                    Triangle::new(a, b, c).area_normal().z > 0.0,
                    "{turns}: it faces out"
                );
            }
        }
    }
}

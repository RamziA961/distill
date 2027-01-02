//! Finds what is wrong with a mesh.

use glam::Vec3;

use super::{
    TriangleMesh,
    crossings::crossings,
    sides::{Side, sorted_sides},
};
use crate::{geometry::rounding, groups::Groups, parallel};

/// How far two neighbouring triangles have to turn away from each other to count as a fold: this is
/// the cosine of the angle between their normals, and stands for about 154 degrees. A solid can have
/// an edge as sharp as that, but hardly ever does.
const FOLDED: f32 = -0.9;

/// A triangle is a sliver if it is this many times as long as it is high.
const SLIVER: f32 = 100.0;

/// What is wrong with a mesh. A slicer or a CAD program may refuse a mesh with such problems, or
/// repair it in a way that changes its shape.
///
/// Triangles are given by their positions in [`TriangleMesh::triangles`], and an edge by the two
/// vertices at its ends. Triangles are only neighbours if they share the vertices themselves, and not
/// just places. This is always so for a mesh that was read from a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MeshCheck {
    /// Neighbours that lie on each other, facing opposite ways, like paper with a crease. The
    /// surface is in the right place there, but goes back over itself.
    pub folds: Vec<[u32; 2]>,
    /// Triangles that are so thin that they are hardly more than a line. They are harmless in most
    /// programs, but it is hard to tell which way one faces.
    pub slivers: Vec<u32>,
    /// Edges with only one triangle, which are those around holes.
    pub open_edges: Vec<[u32; 2]>,
    /// Edges with more than two triangles. It is not clear there what is inside the solid.
    pub crowded_edges: Vec<[u32; 2]>,
    /// Edges between two triangles of which one faces into the solid.
    pub turned_edges: Vec<[u32; 2]>,
    /// Pairs of triangles that cut through each other, so that the surface is on both sides of itself.
    /// Parts that only touch have none. A pair is missed if a corner of the one lies exactly in the
    /// plane of the other where they meet, as it then only touches it, and the next triangle goes on
    /// from there.
    pub crossings: Vec<[u32; 2]>,
    /// How many separate parts the mesh has. This is not a problem in itself.
    pub parts: usize,
}

impl MeshCheck {
    /// Checks `mesh`. In a browser, this pauses so that the page can draw.
    pub async fn of(mesh: &TriangleMesh) -> Self {
        let count = mesh.triangles.len() as u32;
        let facing = async { parallel::each(count, |triangle| Facing::of(mesh, triangle)) };
        let (parts, facing) = parallel::both_with_pauses(|| parts(mesh), facing).await;
        parallel::pause().await;
        let (of_neighbours, crossings) =
            parallel::both_with_pauses(|| Self::of_neighbours(mesh, &facing), crossings(mesh))
                .await;
        Self {
            crossings,
            parts,
            ..of_neighbours
        }
    }

    /// Checks each triangle of `mesh` by itself and with its neighbours, which finds everything but
    /// the crossings and the parts. `facing` has an entry for each triangle.
    fn of_neighbours(mesh: &TriangleMesh, facing: &[Facing]) -> Self {
        let count = mesh.triangles.len() as u32;
        let slivers = (0..count).filter(|&triangle| facing[triangle as usize].is_sliver);
        let mut check = Self {
            slivers: slivers.collect(),
            ..Self::default()
        };

        for on_edge in sorted_sides(mesh).chunk_by(|one, other| one.edge == other.edge) {
            let edge = on_edge[0].edge.into();
            match on_edge {
                [_] => check.open_edges.push(edge),
                [one, other] if starts_at(mesh, one) == starts_at(mesh, other) => {
                    // Triangles that face the same way run along their edge in opposite directions.
                    check.turned_edges.push(edge);
                }
                [one, other] => {
                    let [a, b] = [one, other].map(|side| facing[side.triangle as usize].normal);
                    if a.dot(b) < FOLDED {
                        check.folds.push([one.triangle, other.triangle]);
                    }
                }
                _ => check.crowded_edges.push(edge),
            }
        }
        check
    }

    /// Whether the mesh encloses a solid, so that it is clear everywhere what is inside.
    pub fn is_solid(&self) -> bool {
        let edges = [&self.open_edges, &self.crowded_edges, &self.turned_edges];
        edges.iter().all(|edges| edges.is_empty()) && self.crossings.is_empty()
    }
}

/// The vertex that a side starts at.
fn starts_at(mesh: &TriangleMesh, side: &Side) -> u32 {
    mesh.triangles[side.triangle as usize][side.start]
}

/// Which way a triangle faces.
struct Facing {
    /// Its length is 1, or 0 if the triangle is too thin to tell.
    normal: Vec3,
    is_sliver: bool,
}

impl Facing {
    fn of(mesh: &TriangleMesh, triangle: u32) -> Self {
        let t = mesh.triangle(triangle as usize);
        let normal = t.area_normal();
        let sides = [t.a.distance(t.b), t.b.distance(t.c), t.c.distance(t.a)];
        let longest = sides.into_iter().fold(0.0, f32::max);
        let height = 2.0 * normal.length() / longest.max(f32::MIN_POSITIVE);
        Self {
            normal: match height > rounding([t.a, t.b, t.c]) {
                true => normal.normalize_or_zero(),
                false => Vec3::ZERO,
            },
            is_sliver: height * SLIVER <= longest,
        }
    }
}

/// How many separate parts `mesh` has. Triangles that share a vertex are in the same one.
fn parts(mesh: &TriangleMesh) -> usize {
    let mut groups = Groups::new(mesh.positions.len());
    let mut is_used = vec![false; mesh.positions.len()];
    let mut parts = 0;
    for triangle in &mesh.triangles {
        let [a, b, c] = triangle.map(|corner| corner as usize);
        for corner in [a, b, c] {
            parts += usize::from(!std::mem::replace(&mut is_used[corner], true));
        }
        parts -= usize::from(groups.join(a, b)) + usize::from(groups.join(b, c));
    }
    parts
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use futures_lite::future::block_on;

    use super::*;

    /// A cube from `low`, with sides of 1.
    fn cube(low: Vec3) -> TriangleMesh {
        let positions = (0..8u8)
            .map(|i| low + Vec3::from([i & 1, i >> 1 & 1, i >> 2].map(f32::from)))
            .collect();
        let sides = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        TriangleMesh {
            positions,
            triangles: (sides.into_iter())
                .flat_map(|[a, b, c, d]| [[a, b, c], [a, c, d]])
                .collect(),
        }
    }

    /// Flat triangles in a strip, with the corners at `xs` lying in turn at the bottom and the top.
    fn strip(xs: &[f32]) -> TriangleMesh {
        TriangleMesh {
            positions: (xs.iter().zip(0u8..))
                .map(|(&x, i)| Vec3::new(x, f32::from(i % 2), 0.0))
                .collect(),
            triangles: (0..xs.len() as u32 - 2)
                .map(|i| match i % 2 {
                    0 => [i, i + 2, i + 1],
                    _ => [i, i + 1, i + 2],
                })
                .collect(),
        }
    }

    #[test]
    fn nothing_is_wrong_with_cubes() {
        let mut two = cube(Vec3::ZERO);
        let other = cube(Vec3::splat(100.0));
        two.positions.extend(other.positions);
        let moved = (other.triangles.iter()).map(|triangle| triangle.map(|corner| corner + 8));
        two.triangles.extend(moved);
        let fine = MeshCheck {
            parts: 2,
            ..MeshCheck::default()
        };
        assert_eq!(block_on(MeshCheck::of(&two)), fine);
        assert!(fine.is_solid());
    }

    #[test]
    fn a_missing_triangle_leaves_a_hole() {
        let mut mesh = cube(Vec3::ZERO);
        mesh.triangles.remove(0);
        let check = block_on(MeshCheck::of(&mesh));
        assert_eq!(check.open_edges, [[0, 2], [0, 3], [2, 3]]);
        assert!(!check.is_solid());
    }

    #[test]
    fn a_triangle_that_faces_inwards_is_found() {
        let mut mesh = cube(Vec3::ZERO);
        mesh.triangles[0].swap(1, 2);
        let check = block_on(MeshCheck::of(&mesh));
        assert_eq!(check.turned_edges, [[0, 2], [0, 3], [2, 3]]);
        assert!(check.folds.is_empty() && !check.is_solid());
    }

    #[test]
    fn cubes_that_share_an_edge_crowd_it() {
        let mut mesh = cube(Vec3::ZERO);
        let other = cube(Vec3::new(1.0, 1.0, 0.0));
        // The edge from 0 to 4 of the second cube is that from 3 to 7 of the first.
        let shared = |corner| match corner {
            0 => 3,
            4 => 7,
            other => other + 8,
        };
        mesh.positions.extend(other.positions);
        let moved = (other.triangles.iter()).map(|triangle| triangle.map(shared));
        mesh.triangles.extend(moved);
        let check = block_on(MeshCheck::of(&mesh));
        assert_eq!(check.crowded_edges, [[3, 7]]);
        assert_eq!(check.parts, 1);
    }

    /// A cube and another one from `low`, turned together by `turn`.
    fn two_cubes(low: Vec3, turn: Quat) -> TriangleMesh {
        let mut mesh = cube(Vec3::ZERO);
        let other = cube(low);
        mesh.positions.extend(other.positions);
        let moved = (other.triangles.iter()).map(|triangle| triangle.map(|corner| corner + 8));
        mesh.triangles.extend(moved);
        for position in &mut mesh.positions {
            *position = turn * *position + 3.0 * Vec3::ONE;
        }
        mesh
    }

    #[test]
    fn cubes_that_reach_into_each_other_cross() {
        for low in [[0.5, 0.6, 0.7], [0.5, 0.5, 0.5], [0.9, 0.0, 0.3]] {
            let check = block_on(MeshCheck::of(&two_cubes(low.into(), Quat::IDENTITY)));
            assert!(
                !check.crossings.is_empty() && !check.is_solid(),
                "from {low:?}"
            );
        }
    }

    /// Parts can stand against each other. Turned, rounding moves their corners a little.
    #[test]
    fn cubes_that_only_touch_are_solid() {
        for low in [
            [1.0, 0.0, 0.0],
            [1.0, 0.5, 0.0],
            [1.0, 0.5, 0.5],
            [1.0, 0.3, 0.6],
            [1.0, 1.0, 0.5],
            [1.0, 1.0, 1.0],
        ] {
            for turns in 0..50_u8 {
                let axis = Vec3::new(1.0, 2.0, 3.0).normalize();
                let turn = Quat::from_axis_angle(axis, 0.13 * f32::from(turns));
                let check = block_on(MeshCheck::of(&two_cubes(low.into(), turn)));
                assert!(check.is_solid(), "from {low:?}, turn {turns}: {check:?}");
            }
        }
    }

    /// The strip goes back over itself where a corner lies behind the one before.
    #[test]
    fn a_surface_that_goes_back_over_itself_is_folded() {
        assert!(
            block_on(MeshCheck::of(&strip(&[0.0, 0.5, 1.0, 1.5, 2.0, 2.5])))
                .folds
                .is_empty()
        );
        let check = block_on(MeshCheck::of(&strip(&[0.0, 0.5, 1.0, 1.5, 0.8, 2.5])));
        assert_eq!(check.folds, [[1, 2], [2, 3]]);
    }

    /// However large the mesh is, only the shape of a triangle counts. One without any height faces
    /// no way, so it is not a fold.
    #[test]
    fn a_thin_triangle_is_a_sliver_and_not_a_fold() {
        for size in [0.001, 1.0, 1000.0] {
            let mut mesh = strip(&[0.0, 0.5, 1.0, 1.5]);
            mesh.positions[1] = Vec3::new(0.5, 0.0, 0.0);
            let check = block_on(MeshCheck::of(&mesh.scaled(size)));
            assert_eq!(check.slivers, [0]);
            assert!(check.folds.is_empty());
        }
    }

    /// The same triangle faces backwards by a hair in both meshes. Far from the origin, a float cannot
    /// place its corners any better than that, so it says nothing there.
    #[test]
    fn a_fold_as_small_as_a_rounding_error_does_not_count() {
        let folds = |away: f32| {
            let mut mesh = strip(&[0.0, 0.5, 1.0, 1.5].map(|x| away + x));
            mesh.positions[1].y = -1e-4;
            block_on(MeshCheck::of(&mesh)).folds
        };
        assert_eq!(folds(0.0), [[0, 1]]);
        assert!(folds(1000.0).is_empty());
    }
}

//! Finds triangles of a mesh that cut through each other.
//!
//! A mesh has millions of triangles, so they cannot all be compared with each other. Each is only
//! compared with those in the boxes of a [`Tree`] that overlap its own.

use glam::DVec3;

use super::TriangleMesh;
use crate::{
    geometry::{Triangle, rounding},
    parallel,
    tree::{GpuBvhNode, Tree},
};

/// How many triangles the smallest boxes have.
const LEAF_SIZE: usize = 4;

/// How many of the smallest boxes are searched from before the search can pause.
const LEAVES_AT_ONCE: usize = 256;

/// The pairs of triangles in `mesh` that cut through each other, in order, each with the lower
/// position in [`TriangleMesh::triangles`] first.
///
/// Triangles that only touch do not count, which includes those that go as little into each other
/// as a float is rounded by. Neither do those that lie in the same plane. Two with a common edge
/// never count, as they can only lie on each other.
pub(super) async fn crossings(mesh: &TriangleMesh) -> Vec<[u32; 2]> {
    if mesh.triangles.is_empty() {
        return Vec::new();
    }
    let triangles: Vec<_> = mesh.iter_triangles().collect();
    let tree = Tree::around_with_pauses(&triangles, LEAF_SIZE).await;
    let leaves: Vec<_> = tree.nodes.iter().filter(|node| node.is_leaf()).collect();
    let leaves: Vec<_> = leaves.chunks(LEAVES_AT_ONCE).collect();
    let found = parallel::each_with_pauses(leaves.len() as u32, |some| {
        (leaves[some as usize].iter())
            .flat_map(|leaf| crossings_from(&triangles, &tree, leaf))
            .collect::<Vec<_>>()
    });
    let found = found.await;
    let mut found: Vec<_> = found.into_iter().flatten().collect();
    found.sort_unstable();
    found
}

/// The pairs of `triangles` that cut through each other, of which one is in `leaf`, and the other in
/// the same leaf of `tree` or in a later one.
fn crossings_from(triangles: &[Triangle], tree: &Tree, leaf: &GpuBvhNode) -> Vec<[u32; 2]> {
    let mut found = Vec::new();
    let mut to_see = vec![&tree.nodes[0]];
    while let Some(node) = to_see.pop() {
        if !leaf.bounds().overlaps(&node.bounds()) {
            continue;
        }
        if !node.is_leaf() {
            to_see.extend([node.left, node.right].map(|child| &tree.nodes[child as usize]));
            continue;
        }
        if node.left < leaf.left {
            continue;
        }
        for (i, &a) in tree.triangles_in(leaf).iter().enumerate() {
            let one = &triangles[a as usize];
            let bounds = one.bounds();
            let start = if node.left == leaf.left { i + 1 } else { 0 };
            for &b in &tree.triangles_in(node)[start..] {
                let other = &triangles[b as usize];
                if bounds.overlaps(&other.bounds()) && cut_through(one, other) {
                    found.push([a.min(b), a.max(b)]);
                }
            }
        }
    }
    found
}

/// Whether two triangles cut through each other.
///
/// Their planes meet in a line. Where a triangle goes through the plane of the other, it covers a
/// stretch of that line. The two cut through each other if they both cover the same part of it.
///
/// The method is from Möller, *A Fast Triangle-Triangle Intersection Test*.
fn cut_through(a: &Triangle, b: &Triangle) -> bool {
    let [a, b] = [a, b].map(|t| [t.a, t.b, t.c]);
    // Going less far than this into each other can come from rounding alone.
    let least = f64::from(rounding(a.into_iter().chain(b)));
    let [a, b] = [a, b].map(|corners| corners.map(|corner| corner.as_dvec3()));
    let normal = |[a, b, c]: [DVec3; 3]| (b - a).cross(c - a).normalize_or_zero();
    // How far each corner of a triangle is above the plane of the other, if it is on both sides.
    let heights = |corners: [DVec3; 3], other: [DVec3; 3], normal: DVec3| {
        let heights = corners.map(|corner| normal.dot(corner - other[0]));
        let reaches = |side: f64| heights.iter().any(|height| side * height > least);
        (reaches(1.0) && reaches(-1.0)).then_some(heights)
    };
    let across_b = normal(b);
    let Some(above_b) = heights(a, b, across_b) else {
        return false;
    };
    let across_a = normal(a);
    let Some(above_a) = heights(b, a, across_a) else {
        return false;
    };
    let line = across_a.cross(across_b).normalize_or_zero();
    let [a_from, a_to] = stretch(a, above_b, line);
    let [b_from, b_to] = stretch(b, above_a, line);
    a_to.min(b_to) - a_from.max(b_from) > least
}

/// Where the triangle with these `corners` starts and ends to go through a plane, measured along
/// `line`. `heights` is how far each corner is above the plane.
fn stretch(corners: [DVec3; 3], heights: [f64; 3], line: DVec3) -> [f64; 2] {
    let along = corners.map(|corner| line.dot(corner));
    (0..3)
        .map(|corner| (corner, (corner + 1) % 3))
        .filter(|&(one, other)| (heights[one] > 0.0) != (heights[other] > 0.0))
        .map(|(one, other)| {
            let part = heights[one] / (heights[one] - heights[other]);
            along[one] + part * (along[other] - along[one])
        })
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[from, to], at| {
            [from.min(at), to.max(at)]
        })
}

#[cfg(test)]
mod tests {
    use futures_lite::future::block_on;
    use glam::Vec3;

    use super::*;
    use crate::random::Random;

    fn crossings(mesh: &TriangleMesh) -> Vec<[u32; 2]> {
        block_on(super::crossings(mesh))
    }

    /// The mesh with triangles between these corners, of which none are shared.
    fn apart(corners: &[[f32; 3]]) -> TriangleMesh {
        TriangleMesh {
            positions: corners.iter().copied().map(Vec3::from).collect(),
            triangles: (0..corners.len() as u32 / 3)
                .map(|i| [3 * i, 3 * i + 1, 3 * i + 2])
                .collect(),
        }
    }

    const FLAT: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 4.0, 0.0]];

    /// The pairs that cross of a flat triangle and the one with these corners.
    fn with_flat(other: [[f32; 3]; 3]) -> Vec<[u32; 2]> {
        crossings(&apart(&[FLAT, other].concat()))
    }

    #[test]
    fn triangles_that_cut_through_each_other_are_found() {
        // It stands in the middle of the flat one.
        let standing = [[1.0, 1.0, -1.0], [1.0, 1.0, 1.0], [1.5, 1.0, 1.0]];
        assert_eq!(with_flat(standing), [[0, 1]]);
        // A corner of the flat one goes through this one.
        let wide = [[-9.0, 0.5, -9.0], [9.0, 0.5, -9.0], [0.5, 0.5, 9.0]];
        assert_eq!(with_flat(wide), [[0, 1]]);
    }

    #[test]
    fn triangles_that_only_touch_or_lie_in_a_plane_do_not_cross() {
        let on_top = [[1.0, 1.0, 0.0], [1.0, 1.0, 1.0], [1.5, 1.0, 1.0]];
        let same_plane = [[1.0, 1.0, 0.0], [9.0, 1.0, 0.0], [1.0, 9.0, 0.0]];
        let above = FLAT.map(|[x, y, _]| [x, y, 1e-6]);
        let beside = [[5.0, 5.0, -1.0], [5.0, 5.0, 1.0], [6.0, 5.0, 1.0]];
        for other in [on_top, same_plane, above, beside] {
            assert_eq!(with_flat(other), [[0; 2]; 0], "{other:?}");
        }
    }

    /// The side goes through the edge that two triangles share, so it cuts both of them.
    #[test]
    fn a_side_through_a_common_edge_crosses() {
        let left = [[0.0, 0.0, 0.0], [0.0, 4.0, 0.0], [-4.0, 0.0, 0.0]];
        let through = [[-1.0, 1.0, -1.0], [1.0, 1.0, 1.0], [0.0, 2.0, 2.0]];
        let mesh = apart(&[FLAT, left, through].concat());
        assert!(!crossings(&mesh).is_empty());
    }

    /// The same triangles cut into each other by a hair in both meshes. Far from the origin, a float
    /// cannot place their corners any better than that.
    #[test]
    fn a_cut_as_small_as_a_rounding_error_does_not_count() {
        let cut = |away: f32| {
            let low = [[1.0, 1.0, -1e-5], [1.0, 1.0, 1.0], [1.5, 1.0, 1.0]];
            let corners = [FLAT, low].concat();
            crossings(&apart(
                &corners
                    .iter()
                    .map(|[x, y, z]| [away + x, *y, *z])
                    .collect::<Vec<_>>(),
            ))
        };
        assert_eq!(cut(0.0), [[0, 1]]);
        assert!(cut(1000.0).is_empty());
    }

    /// They have the corner 0 in common, which is where neighbours meet. They only cross if one
    /// goes through the other somewhere else.
    #[test]
    fn triangles_with_a_common_corner_can_cross() {
        let fan = |last: [f32; 3]| {
            let corners = [FLAT.as_slice(), &[[2.0, 1.0, -1.0], last]].concat();
            crossings(&TriangleMesh {
                positions: corners.into_iter().map(Vec3::from).collect(),
                triangles: vec![[0, 1, 2], [0, 3, 4]],
            })
        };
        assert_eq!(fan([1.0, 2.0, 1.0]), [[0, 1]]);
        assert_eq!(fan([1.0, 2.0, -1.0]), [[0; 2]; 0]);
    }

    /// The boxes only save work, so they must not hide any pair. The triangles are scattered in
    /// a cube and of very different sizes.
    #[test]
    fn the_boxes_hide_no_pair() {
        let mut random = Random(1);
        let mut corners = Vec::new();
        for triangle in 0..600 {
            let middle = random.point();
            let size = if triangle % 50 == 0 { 1.5 } else { 0.1 };
            corners.extend([0; 3].map(|_| (middle + size * (random.point() - 0.5)).to_array()));
        }
        let mesh = apart(&corners);
        let all: Vec<_> = (0..600)
            .flat_map(|a| (a + 1..600).map(move |b| [a, b]))
            .filter(|pair| {
                let [a, b] = pair.map(|triangle| mesh.triangle(triangle as usize));
                cut_through(&a, &b)
            })
            .collect();
        assert!(all.len() > 50, "only {} pairs cross", all.len());
        assert_eq!(crossings(&mesh), all);
    }

    #[test]
    fn a_mesh_without_triangles_has_no_crossings() {
        assert!(crossings(&TriangleMesh::default()).is_empty());
    }
}

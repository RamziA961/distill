//! What [`MeshCheck`] finds in a mesh.

use std::collections::HashMap;

use bevy::prelude::*;
use distill_core::{MeshCheck, TriangleMesh};

use super::{Kind, Problem, corners};

/// The kinds of problems that a mesh can have.
const KINDS: [Kind; 6] = [
    Kind::Hole,
    Kind::Crowded,
    Kind::Turned,
    Kind::Crossing,
    Kind::Fold,
    Kind::Sliver,
];

/// Everything that `check` found in `mesh`, by kind. Each kind is there, with its largest first.
pub fn find(mesh: &TriangleMesh, check: &MeshCheck) -> Vec<(Kind, Vec<Problem>)> {
    let edges = [&check.open_edges, &check.crowded_edges, &check.turned_edges];
    let around = facing(mesh, edges.into_iter().flatten());
    let of_edges = |edges: &[[u32; 2]]| {
        let problem = |edge: &[u32; 2]| {
            let ends = edge.map(|vertex| mesh.positions[vertex as usize]);
            Problem::new(
                ends.to_vec(),
                edge.iter().map(|vertex| around[vertex]).sum(),
            )
        };
        edges.iter().map(problem).collect()
    };
    let of_triangles = |triangles: &[u32]| {
        let triangles = triangles.iter().map(|&at| mesh.triangle(at as usize));
        let triangles: Vec<_> = triangles.collect();
        let corners = corners(triangles.iter().copied());
        // The two of a fold face opposite ways, and the larger one is more likely to be right.
        Problem::new(corners, triangles.iter().map(|t| t.area_normal()).sum())
    };
    let of_pairs = |pairs: &[[u32; 2]]| pairs.iter().map(|two| of_triangles(two)).collect();
    (KINDS.into_iter())
        .map(|kind| {
            let mut problems: Vec<Problem> = match kind {
                Kind::Hole => of_edges(&check.open_edges),
                Kind::Crowded => of_edges(&check.crowded_edges),
                Kind::Turned => of_edges(&check.turned_edges),
                Kind::Crossing => of_pairs(&check.crossings),
                Kind::Fold => of_pairs(&check.folds),
                Kind::Sliver => check
                    .slivers
                    .iter()
                    .map(|&one| of_triangles(&[one]))
                    .collect(),
                Kind::InSolid(_) => Vec::new(),
            };
            problems.sort_by(|a, b| b.size.total_cmp(&a.size));
            (kind, problems)
        })
        .collect()
}

/// The way that the surface of `mesh` faces around each vertex of `edges`, longer for larger
/// triangles.
fn facing<'a>(
    mesh: &TriangleMesh,
    edges: impl Iterator<Item = &'a [u32; 2]>,
) -> HashMap<u32, Vec3> {
    let vertices = edges.flatten().map(|&vertex| (vertex, Vec3::ZERO));
    let mut facing: HashMap<u32, Vec3> = vertices.collect();
    if facing.is_empty() {
        return facing;
    }
    for (corners, triangle) in mesh.triangles.iter().zip(mesh.iter_triangles()) {
        for vertex in corners {
            if let Some(sum) = facing.get_mut(vertex) {
                *sum += triangle.area_normal();
            }
        }
    }
    facing
}

#[cfg(test)]
mod tests {
    use bevy::tasks::block_on;

    use super::*;

    /// The problems of this kind in the mesh with these corners and triangles.
    fn problems(kind: Kind, positions: &[[f32; 3]], triangles: &[[u32; 3]]) -> Vec<Problem> {
        let mesh = TriangleMesh {
            positions: positions.iter().copied().map(Vec3::from).collect(),
            triangles: triangles.to_vec(),
        };
        let found = find(&mesh, &block_on(MeshCheck::of(&mesh)));
        let of_kind = found.into_iter().find(|(other, _)| *other == kind);
        of_kind.unwrap().1
    }

    #[test]
    fn a_hole_has_its_edges_the_longest_first_seen_from_outside() {
        let corners = [[0.0; 3], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let found = problems(Kind::Hole, &corners, &[[0, 1, 2]]);
        let sizes: Vec<_> = found.iter().map(|problem| problem.size).collect();
        assert_eq!(sizes, [5_f32.sqrt(), 2.0, 1.0]);
        assert!(found.iter().all(|problem| problem.outward == Vec3::Z));
        assert_eq!(found[1].center, Vec3::X);
    }

    /// The second triangle is folded back over the first, and is smaller.
    #[test]
    fn a_fold_has_both_triangles_and_is_seen_from_where_the_larger_one_faces() {
        let corners = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.2, 0.2, 0.0]];
        let found = problems(Kind::Fold, &corners, &[[0, 1, 2], [1, 0, 3]]);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].corners.len(), found[0].outward), (6, Vec3::Z));
    }
}

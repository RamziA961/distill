//! The problems of a mesh as places to look at, from what [`MeshCheck`] found.

use std::collections::HashMap;

use bevy::prelude::*;
use distill_core::{MeshCheck, TriangleMesh};
use strum::IntoEnumIterator;

/// A kind of problem that can be marked in the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, strum::EnumIter)]
pub enum Kind {
    /// An edge with only one triangle.
    Hole,
    /// An edge with more than two triangles.
    Crowded,
    /// An edge at which one triangle faces inwards.
    Turned,
    /// Two triangles that cut through each other.
    Crossing,
    /// Two triangles that lie on each other.
    Fold,
    /// A triangle that is hardly more than a line.
    Sliver,
}

impl Kind {
    /// Its colour in the view, as linear red, green and blue.
    pub fn color(self) -> [f32; 3] {
        match self {
            Self::Hole => [1.0, 0.05, 0.05],
            Self::Crowded => [1.0, 0.05, 0.8],
            Self::Turned => [0.05, 0.35, 1.0],
            Self::Crossing => [1.0, 0.9, 0.05],
            Self::Fold => [1.0, 0.5, 0.0],
            Self::Sliver => [0.1, 0.8, 0.5],
        }
    }
}

/// One place where something is wrong, in the units and space of the mesh.
pub struct Problem {
    /// The corners of the triangles that are wrong, or the ends of the edge that is.
    pub corners: Vec<Vec3>,
    /// The middle of it.
    pub center: Vec3,
    /// The direction from which it can be seen best. It is zero if there is none.
    pub outward: Vec3,
    /// How far apart its corners are.
    pub size: f32,
}

impl Problem {
    fn new(corners: Vec<Vec3>, outward: Vec3) -> Self {
        let center = corners.iter().sum::<Vec3>() / corners.len() as f32;
        let furthest = corners.iter().map(|corner| corner.distance(center));
        Self {
            size: 2.0 * furthest.fold(0.0, f32::max),
            center,
            corners,
            outward: outward.normalize_or_zero(),
        }
    }
}

/// Everything that `check` found in `mesh`, by kind. Each kind is there, with its largest first.
pub fn find(mesh: &TriangleMesh, check: &MeshCheck) -> HashMap<Kind, Vec<Problem>> {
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
        let corners = triangles.iter().flat_map(|t| [t.a, t.b, t.c]).collect();
        // The two of a fold face opposite ways, and the larger one is more likely to be right.
        Problem::new(corners, triangles.iter().map(|t| t.area_normal()).sum())
    };
    let of_pairs = |pairs: &[[u32; 2]]| pairs.iter().map(|two| of_triangles(two)).collect();
    Kind::iter()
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
        let mut found = find(&mesh, &block_on(MeshCheck::of(&mesh)));
        found.remove(&kind).unwrap()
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

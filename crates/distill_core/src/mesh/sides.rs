//! The sides of a mesh's triangles, by the edge that they lie on. This is how to find the triangles
//! that meet at an edge.

use super::TriangleMesh;

/// An edge between two vertices, whichever way it runs.
pub(crate) fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

/// A side of a triangle.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Side {
    /// The edge that it lies on: see [`key`].
    pub edge: (u32, u32),
    pub triangle: u32,
    /// Which of the triangle's corners it starts at.
    pub start: usize,
}

/// The sides of `triangles`, which are given by their positions in `mesh`. Sort them to bring those
/// on the same edge together.
pub(crate) fn sides_of(
    mesh: &TriangleMesh,
    triangles: impl IntoIterator<Item = u32>,
) -> impl Iterator<Item = Side> {
    triangles.into_iter().flat_map(|triangle| {
        let corners = mesh.triangles[triangle as usize];
        (0..3).map(move |start| Side {
            edge: key(corners[start], corners[(start + 1) % 3]),
            triangle,
            start,
        })
    })
}

/// All sides of `mesh`, sorted, so that those on the same edge are together.
///
/// A mesh has millions of them, but only a few at each vertex. So they are first put where those of
/// their edge's first vertex belong, and only need to be sorted among those.
pub(crate) fn sorted_sides(mesh: &TriangleMesh) -> Vec<Side> {
    let all = || sides_of(mesh, 0..mesh.triangles.len() as u32);
    // First how many sides each vertex has, and then where its next one goes.
    let mut next = vec![0; mesh.positions.len()];
    for side in all() {
        next[side.edge.0 as usize] += 1;
    }
    // Those of a vertex come after those of all vertices before it.
    let mut before = 0;
    for next in &mut next {
        before += std::mem::replace(next, before);
    }
    let Some(any) = all().next() else {
        return Vec::new();
    };
    let mut sides = vec![any; before];
    for side in all() {
        let next = &mut next[side.edge.0 as usize];
        sides[*next] = side;
        *next += 1;
    }
    for at_vertex in sides.chunk_by_mut(|a, b| a.edge.0 == b.edge.0) {
        at_vertex.sort_unstable();
    }
    sides
}

impl TriangleMesh {
    /// The triangle on the other side of each of a triangle's edges: the first of them from its
    /// first corner to its second. There is none at the rim of a hole, or where more than two
    /// triangles meet.
    pub fn neighbours(&self) -> Vec<[Option<u32>; 3]> {
        let sides = sorted_sides(self);
        let mut beside = vec![[None; 3]; self.triangles.len()];
        for pair in sides.chunk_by(|a, b| a.edge == b.edge) {
            if let [a, b] = pair {
                beside[a.triangle as usize][a.start] = Some(b.triangle);
                beside[b.triangle as usize][b.start] = Some(a.triangle);
            }
        }
        beside
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::random::Random;

    #[test]
    fn sides_are_sorted_by_their_edge() {
        let mut random = Random(1);
        let mut vertex = || (random.number() * 39.0) as u32;
        let mesh = TriangleMesh {
            // The last ones have no triangles.
            positions: vec![Vec3::ZERO; 45],
            triangles: (0..300).map(|_| [vertex(), vertex(), vertex()]).collect(),
        };
        let mut sides: Vec<Side> = sides_of(&mesh, 0..300).collect();
        sides.sort_unstable();
        assert!(sorted_sides(&mesh) == sides);
        assert!(sorted_sides(&TriangleMesh::default()).is_empty());
    }

    #[test]
    fn neighbours_are_across_each_edge() {
        // Two triangles of a square, and a third on its own.
        let mesh = TriangleMesh {
            positions: vec![Vec3::ZERO; 7],
            triangles: vec![[0, 1, 2], [0, 2, 3], [4, 5, 6]],
        };
        let beside = mesh.neighbours();
        assert_eq!(beside[0], [None, None, Some(1)]);
        assert_eq!(beside[1], [Some(0), None, None]);
        assert_eq!(beside[2], [None; 3]);
    }

    #[test]
    fn there_is_no_neighbour_where_three_triangles_meet() {
        let mesh = TriangleMesh {
            positions: vec![Vec3::ZERO; 5],
            triangles: vec![[0, 1, 2], [1, 0, 3], [0, 1, 4]],
        };
        assert!(mesh.neighbours().iter().all(|sides| sides[0].is_none()));
    }
}

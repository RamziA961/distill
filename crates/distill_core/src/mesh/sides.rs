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
pub(crate) fn sides_of(mesh: &TriangleMesh, triangles: impl IntoIterator<Item = u32>) -> Vec<Side> {
    (triangles.into_iter())
        .flat_map(|triangle| {
            let corners = mesh.triangles[triangle as usize];
            (0..3).map(move |start| Side {
                edge: key(corners[start], corners[(start + 1) % 3]),
                triangle,
                start,
            })
        })
        .collect()
}

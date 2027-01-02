//! The mesh of a model, and which of its triangles are next to each other.

use distill_core::TriangleMesh;
use glam::DVec3;

/// A mesh that knows what is next to what. It only says roughly where the model is.
#[derive(Debug)]
pub(crate) struct Net {
    pub mesh: TriangleMesh,
    /// The triangle across each side of a triangle.
    pub beside: Vec<[Option<u32>; 3]>,
    /// About how large the triangles are.
    pub voxel: f64,
}

impl Net {
    /// Finds what is next to what in `mesh`, whose triangles are about as large as `voxel`.
    pub fn new(mesh: TriangleMesh, voxel: f32) -> Self {
        Self {
            beside: mesh.neighbours(),
            mesh,
            voxel: f64::from(voxel),
        }
    }

    /// How many triangles there are.
    pub fn len(&self) -> usize {
        self.beside.len()
    }

    /// The triangles next to `triangle`.
    pub fn next_to(&self, triangle: u32) -> impl Iterator<Item = u32> + use<> {
        self.beside[triangle as usize].into_iter().flatten()
    }

    /// Where a vertex is.
    pub fn place(&self, vertex: u32) -> DVec3 {
        self.mesh.positions[vertex as usize].as_dvec3()
    }

    /// The middle of a triangle.
    pub fn middle(&self, triangle: usize) -> DVec3 {
        self.mesh.triangle(triangle).centroid().as_dvec3()
    }

    /// The vertices where a side of a triangle starts and ends. `side` is its number in
    /// [`beside`](Self::beside).
    pub fn side(&self, triangle: usize, side: usize) -> [u32; 2] {
        let corners = self.mesh.triangles[triangle];
        [corners[side], corners[(side + 1) % 3]]
    }

    /// The sides between triangles for which `of` has different values.
    pub fn borders<T: PartialEq>(&self, of: &[T]) -> Vec<[DVec3; 2]> {
        let mut borders = Vec::new();
        for (triangle, beside) in self.beside.iter().enumerate() {
            for (side, other) in beside.iter().enumerate() {
                // Both triangles have this side. It counts for the first.
                let other = other.map(|other| other as usize);
                if other.is_some_and(|other| triangle < other && of[triangle] != of[other]) {
                    borders.push(self.side(triangle, side).map(|vertex| self.place(vertex)));
                }
            }
        }
        borders
    }

    /// A triangle at a place where the mesh is not closed, or where two triangles beside each other
    /// do not face the same way. Both have no clear inside.
    pub fn opening(&self) -> Option<usize> {
        let is_closed = |triangle: usize, number: usize| {
            self.beside[triangle][number].is_some_and(|other| {
                let [from, to] = self.side(triangle, number);
                (0..3).any(|number| self.side(other as usize, number) == [to, from])
            })
        };
        (0..self.len()).find(|triangle| !(0..3).all(|number| is_closed(*triangle, number)))
    }

    /// Groups of triangles that are connected and have the same `kind`. Those without one are left
    /// out.
    pub fn groups<K: PartialEq>(&self, kind: impl Fn(u32) -> Option<K>) -> Vec<Vec<u32>> {
        let mut seen = vec![false; self.len()];
        let mut groups = Vec::new();
        for start in 0..self.len() as u32 {
            let Some(wanted) = kind(start) else { continue };
            if std::mem::replace(&mut seen[start as usize], true) {
                continue;
            }
            let mut group = vec![start];
            let mut next = 0;
            while let Some(&triangle) = group.get(next) {
                for other in self.next_to(triangle) {
                    if !seen[other as usize] && kind(other).as_ref() == Some(&wanted) {
                        seen[other as usize] = true;
                        group.push(other);
                    }
                }
                next += 1;
            }
            groups.push(group);
        }
        groups
    }
}

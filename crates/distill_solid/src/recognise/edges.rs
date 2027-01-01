//! Finishes the faces, and gives each triangle that lies across an edge to one of them.
//!
//! The middle of such a triangle is so near to the edge that it is unclear which way the model faces
//! there, so it was not proved to lie on either face. Anything else that is left is a place that was
//! not recognised. It must not be given to a face, however small it is.

use super::{
    Faces, Place,
    draft::{Draft, connected},
};

/// How far a sample at an edge can be from each of the two faces that meet there, in voxels.
const AT_EDGE: f64 = 0.15;

/// How far from it the faces of an edge are looked for, in voxels. Triangles can be very thin there,
/// so counting them would not say how far away they are.
const AROUND: f64 = 1.0;

impl Draft<'_> {
    /// The finished faces, with what was not recognised.
    pub(super) fn finish(mut self) -> Faces {
        let of_triangles = self.with_edges();
        for face in &mut self.list {
            face.area = 0.0;
        }
        for (face, area) in of_triangles.iter().zip(&self.samples.areas) {
            if let Some(face) = face {
                self.list[*face as usize].area += area;
            }
        }
        let mut unrecognised: Vec<Place> = (connected(self.samples, &of_triangles).iter())
            .filter(|group| of_triangles[group[0] as usize].is_none())
            .map(|group| self.place(group))
            .collect();
        unrecognised.sort_by(|a, b| b.area.total_cmp(&a.area));
        Faces {
            list: self.list,
            of_triangles,
            unrecognised,
        }
    }

    /// The face of each sample, also of those at the edges.
    fn with_edges(&self) -> Vec<Option<u32>> {
        (0..self.of.len() as u32)
            .map(|sample| self.of[sample as usize].or_else(|| self.face_at_edge(sample)))
            .collect()
    }

    /// The nearest face to `sample`, if it is at the edge between that one and another.
    pub(super) fn face_at_edge(&self, sample: u32) -> Option<u32> {
        let point = self.samples.points[sample as usize];
        let mut near: Vec<(u32, f64)> = Vec::new();
        for beside in self.samples.near(sample, AROUND * self.samples.voxel) {
            if let Some(face) = self.of[beside as usize]
                && near.iter().all(|(known, _)| *known != face)
            {
                let off = self.list[face as usize].surface.distance(point).abs();
                if off < AT_EDGE * self.samples.voxel {
                    near.push((face, off));
                }
            }
        }
        let nearest = near.iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
        (near.len() > 1).then_some(nearest.0)
    }

    fn place(&self, samples: &[u32]) -> Place {
        let middle = self.samples.patch(samples).middle();
        let nearest = (samples.iter())
            .map(|sample| self.samples.points[*sample as usize])
            .min_by(|a, b| {
                a.distance_squared(middle)
                    .total_cmp(&b.distance_squared(middle))
            });
        Place {
            point: nearest.expect("at least one sample"),
            area: self.samples.area(samples),
        }
    }
}

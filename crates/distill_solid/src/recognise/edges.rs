//! Makes the borders between the faces follow the edges of the model.
//!
//! Until now, only what was proved to lie on a face has one. The middle of a triangle that lies
//! across an edge is so near to it that it is unclear which way the model faces there. The mesh is
//! also a little rough at the edges, so a few triangles there can have the wrong face, or look like
//! a tiny one of their own.
//!
//! So each face keeps only the triangles that are clearly its own, and grows from those until it
//! meets the others. What fits it best comes first. A face that has none of its own was only the
//! edge between others.
//!
//! Anything else that is left is a place that was not recognised. It must not be given to a face,
//! however small it is.

use std::{cmp::Reverse, collections::BinaryHeap};

use super::{Face, Place, draft::Draft};

/// How far a sample at an edge can be from each of the two faces that meet there, in voxels.
const AT_EDGE: f64 = 0.15;

/// How far a sample can be from a face that grows over it, in voxels.
const REACH: f64 = 0.5;

/// How far from it the faces of an edge are looked for, in voxels. Triangles can be very thin there,
/// so counting them would not say how far away they are.
const AROUND: f64 = 1.0;

impl Draft<'_> {
    /// The finished faces, the face of each triangle, and the places that were not recognised.
    pub(super) fn finish(mut self) -> (Vec<Face>, Vec<Option<u32>>, Vec<Place>) {
        self.meet_at_edges();
        for face in &mut self.list {
            face.area = 0.0;
        }
        for (face, area) in self.of.iter().zip(&self.samples.areas) {
            if let Some(face) = face {
                self.list[*face as usize].area += area;
            }
        }
        let left =
            (self.samples.net).groups(|sample| self.of[sample as usize].is_none().then_some(()));
        let mut unrecognised: Vec<Place> = (left.iter()).map(|group| self.place(group)).collect();
        unrecognised.sort_by(|a, b| b.area.total_cmp(&a.area));
        (self.list, self.of, unrecognised)
    }

    /// Gives each triangle its final face, and removes the faces that none has.
    fn meet_at_edges(&mut self) {
        let samples = 0..self.of.len() as u32;
        // What is left out of this was not recognised.
        let allowed: Vec<Option<u32>> = (samples.clone())
            .map(|sample| self.of[sample as usize].or_else(|| self.face_at_edge(sample)))
            .collect();
        let mut of: Vec<Option<u32>> = (samples.clone())
            .map(|sample| self.of[sample as usize].filter(|own| self.is_clear(sample, *own)))
            .collect();
        let mut next = BinaryHeap::new();
        for sample in samples {
            if let Some(face) = of[sample as usize] {
                next.extend(self.steps(sample, face));
            }
        }
        while let Some(Reverse((_, sample, face))) = next.pop() {
            if of[sample as usize].is_none() && allowed[sample as usize].is_some() {
                of[sample as usize] = Some(face);
                next.extend(self.steps(sample, face));
            }
        }
        self.of = of;
        let keep: Vec<bool> = self.members().iter().map(|own| !own.is_empty()).collect();
        self.retain(&keep);
    }

    /// Whether `sample` is on its `own` face, and not at the edge of another.
    fn is_clear(&self, sample: u32, own: u32) -> bool {
        let at_edge = AT_EDGE * self.samples.net.voxel;
        (self.faces_near(sample).iter()).all(|(face, off)| *face == own || *off > at_edge)
    }

    /// The samples beside `sample` that its `face` can grow over. Each comes after how far it is
    /// from the face, in a unit that is so small that only rounding is less.
    fn steps(&self, sample: u32, face: u32) -> impl Iterator<Item = Reverse<(u64, u32, u32)>> {
        let surface = self.list[face as usize].surface;
        (self.samples.net.next_to(sample)).filter_map(move |next| {
            let off = surface.distance(self.samples.points[next as usize]).abs();
            let units = off / self.samples.precision;
            (off < REACH * self.samples.net.voxel).then_some(Reverse((units as u64, next, face)))
        })
    }

    /// The faces around `sample`, and how far it is from the surface of each.
    fn faces_near(&self, sample: u32) -> Vec<(u32, f64)> {
        let point = self.samples.points[sample as usize];
        let mut near: Vec<(u32, f64)> = Vec::new();
        for beside in self.samples.near(sample, AROUND * self.samples.net.voxel) {
            if let Some(face) = self.of[beside as usize]
                && near.iter().all(|(known, _)| *known != face)
            {
                let off = self.list[face as usize].surface.distance(point).abs();
                near.push((face, off));
            }
        }
        near
    }

    /// The nearest face to `sample`, if it is at the edge between that one and another, or lies
    /// exactly on it. A face can end in a tip that is too thin to have a clear direction.
    pub(super) fn face_at_edge(&self, sample: u32) -> Option<u32> {
        let near = self.faces_near(sample);
        let at_edge = AT_EDGE * self.samples.net.voxel;
        let (face, off) = near.iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
        let is_at_edge = near.iter().filter(|(_, off)| *off < at_edge).count() > 1;
        (is_at_edge || *off < self.samples.precision).then_some(*face)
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

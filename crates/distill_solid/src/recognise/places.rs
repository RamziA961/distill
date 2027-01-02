//! Says what is left over once all faces are found, and why.
//!
//! The mesh can break a narrow strip, such as a tiny bevel, into many small bits. Someone who reads
//! about them wants to know of one place, and not of a hundred. So bits that are close to each other
//! are one place, and bits beside something larger belong to that.

use std::{cmp::Reverse, mem::replace};

use distill_core::Aabb;
use glam::DVec3;

use super::{Cause, Place, draft::Draft};

/// How wide a place has to be for its triangles to say what it is, in voxels.
const WIDE_ENOUGH: f64 = 1.0;

/// How far apart bits of the same place can be, in voxels.
const TOGETHER: f64 = 4.0;

/// How much of a soft seam's border goes on smoothly into a face. The rest is where it ends at the
/// side of the model. The soft seams that were measured had 0.72 or more, and other shapes 0.42 or
/// less.
const SOFT: f64 = 0.6;

/// The border between a place and the faces around it.
#[derive(Default)]
struct Border {
    length: f64,
    /// The length of the part without an edge.
    smooth: f64,
}

impl Draft<'_> {
    /// The places that were not recognised, from the largest.
    pub(super) fn places(&self) -> Vec<Place> {
        let left =
            (self.samples.net).groups(|sample| self.of[sample as usize].is_none().then_some(()));
        let mut places: Vec<Place> = (self.joined(left).iter())
            .map(|samples| self.place(samples))
            .collect();
        places.sort_by(|a, b| b.area.total_cmp(&a.area));
        places
    }

    /// Adds the small ones of `groups` to what is near them.
    fn joined(&self, mut groups: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
        // A place starts from its largest group.
        groups.sort_by_cached_key(|group| Reverse(group.len()));
        let mut of = vec![None; self.samples.len()];
        for (number, group) in groups.iter().enumerate() {
            for sample in group {
                of[*sample as usize] = Some(number);
            }
        }
        let small: Vec<bool> = groups.iter().map(|group| self.is_small(group)).collect();
        let mut beside = vec![Vec::new(); groups.len()];
        for (number, group) in groups.iter().enumerate().filter(|(at, _)| small[*at]) {
            for sample in group {
                let near = self
                    .samples
                    .near(*sample, TOGETHER * self.samples.net.voxel);
                for other in near.iter().filter_map(|near| of[*near as usize]) {
                    beside[number].push(other);
                    beside[other].push(number);
                }
            }
        }
        let mut is_taken = vec![false; groups.len()];
        let mut places = Vec::new();
        // The large ones come first, so that two of them never become one through a bit in between.
        let (bits, large): (Vec<usize>, Vec<usize>) =
            (0..groups.len()).partition(|number| small[*number]);
        for start in large.into_iter().chain(bits) {
            if replace(&mut is_taken[start], true) {
                continue;
            }
            let mut place = Vec::new();
            let mut next = vec![start];
            while let Some(number) = next.pop() {
                place.append(&mut groups[number]);
                for other in &beside[number] {
                    if small[*other] && !replace(&mut is_taken[*other], true) {
                        next.push(*other);
                    }
                }
            }
            places.push(place);
        }
        places
    }

    fn place(&self, samples: &[u32]) -> Place {
        let patch = self.samples.patch(samples);
        let middle = patch.middle();
        let nearest = (patch.points.iter().copied())
            .min_by(|a, b| {
                a.distance_squared(middle)
                    .total_cmp(&b.distance_squared(middle))
            })
            .expect("at least one sample");
        let corners = (samples.iter())
            .flat_map(|sample| self.samples.net.mesh.triangles[*sample as usize])
            .map(|vertex| self.samples.net.place(vertex));
        let (min, max) = corners.fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(min, max), at| {
            (min.min(at), max.max(at))
        });
        Place {
            point: nearest,
            bounds: Aabb::new(min.as_vec3(), max.as_vec3()),
            area: self.samples.area(samples),
            triangles: samples.to_vec(),
            cause: self.cause(samples),
        }
    }

    fn cause(&self, samples: &[u32]) -> Cause {
        let border = self.border(samples);
        if self.is_small(samples) {
            Cause::TooSmall
        } else if border.smooth > SOFT * border.length {
            Cause::SoftSeam
        } else {
            Cause::FreeShape
        }
    }

    /// Whether `samples` are too narrow for anything to be said about them.
    fn is_small(&self, samples: &[u32]) -> bool {
        // A long strip has nearly all of its border along its two sides.
        let width = 2.0 * self.samples.area(samples) / self.border(samples).length;
        width < WIDE_ENOUGH * self.samples.net.voxel
    }

    /// The border between `samples`, which have no face, and the faces around them.
    fn border(&self, samples: &[u32]) -> Border {
        let net = &self.samples.net;
        let mut border = Border::default();
        for sample in samples {
            let corners = net.mesh.triangles[*sample as usize];
            for (side, beside) in net.beside[*sample as usize].into_iter().enumerate() {
                let Some(beside) = beside.filter(|beside| self.of[*beside as usize].is_some())
                else {
                    continue;
                };
                let [from, to] = [corners[side], corners[(side + 1) % 3]];
                let length = net.place(from).distance(net.place(to));
                border.length += length;
                if self.samples.is_smooth(*sample, beside) {
                    border.smooth += length;
                }
            }
        }
        border
    }
}

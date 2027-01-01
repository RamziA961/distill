//! Makes faces that were found one by one agree with each other.

use std::collections::BTreeSet;

use rustc_hash::FxHashSet;

use super::draft::Draft;
use crate::surface::{Axis, Fit, Kind, Surface};

/// How much larger a face has to be to know better where the axis is.
const LARGER: f64 = 5.0;

/// How much of a face has to lie on the surface of the one beside it for them to be one.
const NEARLY_ALL: f64 = 0.97;

impl Draft<'_> {
    /// Joins faces beside each other that lie on the same surface. The samples of a joined face are at
    /// most twice as far off as `within`, however often it grows.
    pub(super) fn join_parts(&mut self, within: f64) {
        // A face that was joined can touch further parts, so this goes on until none are left.
        while self.join_pairs(within) {}
    }

    /// Joins each face with at most one that it is a part of. Whether there were any.
    fn join_pairs(&mut self, within: f64) -> bool {
        let members = self.members();
        let mut into: Vec<Option<u32>> = vec![None; self.list.len()];
        let mut grows = vec![false; self.list.len()];
        for (large, small) in self.smooth_pairs() {
            let is_free = into[large as usize].is_none()
                && into[small as usize].is_none()
                && !grows[small as usize];
            if is_free && self.is_part(&members[small as usize], large, within) {
                into[small as usize] = Some(large);
                grows[large as usize] = true;
            }
        }
        for (small, large) in into.iter().enumerate() {
            if let Some(large) = large {
                for sample in &members[small] {
                    // The few that are off were proved for another surface, and not for this one.
                    let is_on = self.is_on(*sample, *large, within);
                    self.of[*sample as usize] = is_on.then_some(*large);
                }
            }
        }
        for (number, samples) in self.members().iter().enumerate() {
            if grows[number] {
                self.list[number] = self.describe(self.list[number].surface, samples);
            }
        }
        let keep: Vec<bool> = into.iter().map(Option::is_none).collect();
        self.retain(&keep);
        keep.contains(&false)
    }

    /// The pairs of faces that meet somewhere without an edge, with the larger one first. They are
    /// in order, from the largest.
    fn smooth_pairs(&self) -> Vec<(u32, u32)> {
        let area = |face: u32| self.list[face as usize].area;
        let mut pairs: FxHashSet<(u32, u32)> = FxHashSet::default();
        for sample in 0..self.of.len() as u32 {
            for next in self.samples.next_to(sample) {
                if let (Some(a), Some(b)) = (self.of[sample as usize], self.of[next as usize])
                    && a != b
                    && self.samples.is_smooth(sample, next)
                {
                    pairs.insert(if (area(a), b) > (area(b), a) {
                        (a, b)
                    } else {
                        (b, a)
                    });
                }
            }
        }
        let mut pairs: Vec<_> = pairs.into_iter().collect();
        pairs.sort_by(|a, b| area(b.0).total_cmp(&area(a.0)).then(a.cmp(b)));
        pairs
    }

    fn is_part(&self, samples: &[u32], of: u32, within: f64) -> bool {
        let on = samples
            .iter()
            .filter(|sample| self.is_on(**sample, of, within));
        on.count() as f64 > NEARLY_ALL * samples.len() as f64
    }

    /// Whether `sample` is about as near to the surface of `face` as the face's own samples.
    fn is_on(&self, sample: u32, face: u32, within: f64) -> bool {
        let face = &self.list[face as usize];
        let off = face
            .surface
            .distance(self.samples.points[sample as usize])
            .abs();
        off < 2.0 * face.off.max(self.samples.precision).min(within)
    }

    /// Turns round faces around the axis of a much larger one, if that fits them as well. A narrow
    /// face says little about its own axis, and many surfaces fit it.
    pub(super) fn share_axes(&mut self) {
        let members = self.members();
        for (number, samples) in members.iter().enumerate() {
            let face = self.list[number];
            if face.surface.kind() == Kind::Plane {
                continue;
            }
            let larger = self.axes(LARGER * face.area);
            let points = self.samples.patch(samples).points;
            let fit = Fit::of(&face.surface, &points);
            let allowed = Fit {
                usual: fit.usual.max(0.5 * self.samples.precision),
                most: fit.most.max(self.samples.precision),
            };
            let some = self.samples.some_points(samples);
            let shared = Kind::about(&larger)
                .filter_map(|(kind, axis)| Surface::around(kind, axis, &some))
                .find(|surface| {
                    Fit::of(surface, &points).is_as_good_as(allowed, self.samples.precision)
                });
            if let Some(surface) = shared {
                self.list[number] = self.describe(self.tidied(surface, samples), samples);
            }
        }
    }

    /// Gives small holes in the faces to the faces around them. The samples there are a little
    /// further off than the others, because the distances are not exact. All of a hole has to be no
    /// further than `within` from those faces. Otherwise something else is there.
    pub(super) fn fill_holes(&mut self, within: f64) {
        let mut changed = vec![false; self.list.len()];
        for hole in self
            .samples
            .net
            .groups(|sample| Some(self.of[sample as usize]))
        {
            if self.of[hole[0] as usize].is_some() {
                continue;
            }
            let around: BTreeSet<u32> = (hole.iter())
                .flat_map(|sample| self.samples.next_to(*sample))
                .filter_map(|next| self.of[next as usize])
                .collect();
            let lies_on = |sample: u32| {
                (around.iter().copied()).find(|face| {
                    let face = &self.list[*face as usize];
                    self.lies_on(sample, &face.surface, face.faces_out, within)
                })
            };
            let found: Vec<(u32, Option<u32>)> = (hole.iter())
                .map(|sample| (*sample, lies_on(*sample)))
                .collect();
            let is_filled = (found.iter())
                .all(|(sample, face)| face.is_some() || self.face_at_edge(*sample).is_some());
            if is_filled {
                for (sample, face) in found {
                    if let Some(face) = face {
                        self.of[sample as usize] = Some(face);
                        changed[face as usize] = true;
                    }
                }
            }
        }
        for (number, samples) in self.members().iter().enumerate() {
            if changed[number] {
                self.list[number] = self.describe(self.list[number].surface, samples);
            }
        }
    }

    /// The axes of the faces that are larger than `area`, each once, from the largest face.
    pub(super) fn axes(&self, area: f64) -> Vec<Axis> {
        let mut faces: Vec<_> = self.list.iter().filter(|face| face.area > area).collect();
        faces.sort_by(|a, b| b.area.total_cmp(&a.area));
        let mut axes: Vec<Axis> = Vec::new();
        for axis in faces.iter().filter_map(|face| face.surface.axis()) {
            if !axes
                .iter()
                .any(|known| known.is_same_line(&axis, self.samples.precision))
            {
                axes.push(axis);
            }
        }
        axes
    }
}

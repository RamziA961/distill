//! Finds a face by letting a small patch grow.

use std::collections::VecDeque;

use super::{Face, bend::possible_kinds, draft::Draft};
use glam::DVec3;

use crate::{
    samples::Patch,
    surface::{Axis, Fit, Kind, Surface},
};

/// How many samples the first patch has.
const PATCH: usize = 24;

/// How many of its samples would have nearly the same patch.
const ALIKE: usize = 12;

/// Patches with fewer samples say too little. They are at an edge.
const LEAST_PATCH: usize = 10;

/// The fewest samples that a face is found from. Smaller ones cannot be told from chance.
const LEAST_FACE: usize = 24;

/// How much further a patch reaches each time that it grows.
const GROWTH: f64 = 1.8;

/// How many times the surface is fitted again to everything that it reaches. On a face, the first
/// time is enough. On a free shape, the patch can change its size for ever.
const LAST_ROUNDS: usize = 4;

/// The most that the model can face another way than the surface, as the cosine of the angle.
const SAME_WAY: f64 = 0.995;

/// How many more samples a less simple surface has to fit to be chosen.
const CLEARLY_MORE: f64 = 1.1;

/// What to look for.
pub(super) struct Search {
    /// How far the samples of a face may be from its surface.
    pub within: f64,
    /// The axes that are known already.
    pub axes: Vec<Axis>,
    /// Whether to look for surfaces that are not about one of `axes` too.
    pub any_surface: bool,
}

/// What was found around a sample.
pub(super) enum Found {
    Face {
        face: Face,
        samples: Vec<u32>,
    },
    /// There is no face, and no need to look for one from the samples `around` it either.
    Nothing {
        around: Vec<u32>,
    },
}

impl Draft<'_> {
    /// Looks for a face around `seed`.
    pub(super) fn find_from(&self, seed: u32, search: &Search) -> Found {
        let patch = self.samples.around(seed, PATCH);
        let found = if patch.len() < LEAST_PATCH {
            None
        } else {
            (self.known_surface(seed, &patch, search.within))
                .or_else(|| self.surface_around(&search.axes, seed, &patch, search.within))
                .or_else(|| match search.any_surface {
                    true => self.new_surface(seed, &patch, search.within),
                    false => None,
                })
        };
        match found {
            Some((surface, samples)) => {
                let face = self.describe(self.tidied(surface, &samples), &samples);
                if self.is_strip(&face, &samples) {
                    Found::Nothing { around: samples }
                } else {
                    Found::Face { face, samples }
                }
            }
            // The samples nearest to this one would see nearly the same patch.
            None => Found::Nothing {
                around: patch.into_iter().take(ALIKE).collect(),
            },
        }
    }

    /// The surface of another face, if this one lies on it too, as do the ends of two posts of the
    /// same height.
    fn known_surface(&self, seed: u32, patch: &[u32], within: f64) -> Option<(Surface, Vec<u32>)> {
        let points = self.samples.patch(patch).points;
        (self.list.iter())
            .filter(|face| {
                points
                    .iter()
                    .all(|p| face.surface.distance(*p).abs() < within)
            })
            .map(|face| {
                (
                    face.surface,
                    self.grown(seed, &face.surface, f64::MAX, within),
                )
            })
            .find(|(_, samples)| samples.len() >= LEAST_FACE)
    }

    /// A plane, or a round surface about one of `axes`. Some faces are so narrow that they can only
    /// be found this way, as many other surfaces fit them too.
    fn surface_around(
        &self,
        axes: &[Axis],
        seed: u32,
        patch: &[u32],
        within: f64,
    ) -> Option<(Surface, Vec<u32>)> {
        if axes.is_empty() {
            return None;
        }
        let start = self.samples.patch(patch);
        // Most axes of the model have nothing to do with this place.
        let faced: Vec<Axis> = (axes.iter().copied())
            .filter(|axis| {
                (start.points.iter().zip(&start.normals))
                    .take(LEAST_PATCH)
                    .all(|(point, normal)| axis.can_face(*point, *normal))
            })
            .collect();
        let flat = most_on(start.points.clone(), within, |kept| {
            let normals = start.normals.clone();
            let points = kept.to_vec();
            let guess = Surface::guess(Kind::Plane, &Patch { points, normals })?;
            Some(guess.refined(kept))
        });
        let round = Kind::about(&faced).filter_map(|(kind, axis)| {
            most_on(start.points.clone(), within, |points| {
                Surface::around(kind, axis, points)
            })
        });
        let surface = simplest(flat.into_iter().chain(round))?;
        let samples = self.grown(seed, &surface, f64::MAX, within);
        (samples.len() >= LEAST_PATCH).then_some((surface, samples))
    }

    /// The simplest surface that fits around `seed`, with the samples of its face.
    fn new_surface(&self, seed: u32, patch: &[u32], within: f64) -> Option<(Surface, Vec<u32>)> {
        let start = self.samples.patch(patch);
        let candidates = (possible_kinds(&start, within).iter())
            .filter_map(|kind| Surface::guess(*kind, &start))
            .filter_map(|guess| self.grow(seed, patch, guess, within))
            .map(|(surface, samples)| {
                let count = samples.len();
                ((surface, samples), count)
            });
        simplest(candidates)
    }

    /// Lets `patch` grow while `surface` fits it, and fits the surface again each time.
    fn grow(
        &self,
        seed: u32,
        patch: &[u32],
        mut surface: Surface,
        within: f64,
    ) -> Option<(Surface, Vec<u32>)> {
        let mut samples = patch.to_vec();
        let mut reach = 3.0 * self.samples.net.voxel;
        let mut last_rounds = 0;
        while last_rounds < LAST_ROUNDS {
            let points = self.samples.some_points(&samples);
            surface = surface.roughly_refined(&points);
            if Fit::of(&surface, &points).most > 2.0 * within {
                return None;
            }
            // The surface is not exact yet, so what is a little off may still belong to it.
            let more = self.grown(seed, &surface, reach, 2.0 * within);
            let is_everything = reach > self.reach_of(&more, seed);
            let is_settled = is_everything && more.len() == samples.len();
            samples = more;
            if samples.len() < LEAST_PATCH {
                return None;
            }
            if is_settled {
                break;
            }
            if is_everything {
                last_rounds += 1;
            }
            reach *= GROWTH;
        }
        let surface = surface.refined(&self.samples.some_points(&samples));
        let samples = self.grown(seed, &surface, f64::MAX, within);
        (samples.len() >= LEAST_FACE).then_some((surface, samples))
    }

    /// Whether `sample` is no further than `within` from `surface`, and the model faces the same way
    /// there.
    pub(super) fn lies_on(
        &self,
        sample: u32,
        surface: &Surface,
        faces_out: bool,
        within: f64,
    ) -> bool {
        let (point, normal) = self.samples.at(sample);
        let side = if faces_out { 1.0 } else { -1.0 };
        surface.distance(point).abs() <= within
            && side * surface.normal(point).dot(normal) > SAME_WAY
    }

    /// How far `samples` reach from `seed`, and a little further.
    fn reach_of(&self, samples: &[u32], seed: u32) -> f64 {
        let from = self.samples.points[seed as usize];
        let far = (samples.iter())
            .map(|sample| self.samples.points[*sample as usize].distance(from))
            .fold(0.0, f64::max);
        far + 2.0 * self.samples.net.voxel
    }

    /// The samples without a face that lie on `surface` and are connected to `seed`. They are no
    /// further than `reach` from it, and no further than `within` from the surface.
    fn grown(&self, seed: u32, surface: &Surface, reach: f64, within: f64) -> Vec<u32> {
        let samples = &self.samples;
        let from = samples.points[seed as usize];
        let faces_out = surface.normal(from).dot(samples.normals[seed as usize]) > 0.0;
        let fits = |sample: u32| {
            self.of[sample as usize].is_none()
                && samples.points[sample as usize].distance(from) <= reach
                && self.lies_on(sample, surface, faces_out, within)
        };
        let mut seen = rustc_hash::FxHashSet::from_iter([seed]);
        let mut queue = VecDeque::from([seed]);
        let mut found = Vec::new();
        while let Some(sample) = queue.pop_front() {
            if fits(sample) {
                found.push(sample);
                queue.extend(samples.next_to(sample).filter(|next| seen.insert(*next)));
            }
        }
        found
    }
}

/// The first of `candidates`, which start with the simplest, unless a later one fits clearly more
/// samples. Each comes with how many it fits.
fn simplest<T>(candidates: impl Iterator<Item = (T, usize)>) -> Option<T> {
    candidates
        .reduce(|best, next| {
            if next.1 as f64 > CLEARLY_MORE * best.1 as f64 {
                next
            } else {
                best
            }
        })
        .map(|(candidate, _)| candidate)
}

/// The surface that `fit` finds for most of `points`, and how many of them lie on it. Points at an
/// edge can lie on the next face. Leaving out the worst a few times gets rid of them.
fn most_on(
    mut points: Vec<DVec3>,
    within: f64,
    fit: impl Fn(&[DVec3]) -> Option<Surface>,
) -> Option<(Surface, usize)> {
    for _ in 0..8 {
        let surface = fit(&points)?;
        let now = Fit::of(&surface, &points);
        if now.most < within {
            return Some((surface, points.len()));
        }
        let most = (1.5 * now.usual).max(0.5 * within);
        points.retain(|point| surface.distance(*point).abs() < most);
        if points.len() < LEAST_PATCH {
            return None;
        }
    }
    None
}

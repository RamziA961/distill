//! Tells faces from strips of a larger, freer shape.
//!
//! Any smooth shape lies on some cylinder or torus, if the strip is narrow enough. A true face ends
//! where the model starts to bend in another way, at once. Past the end of a strip it bends nearly
//! as before, and only slowly leaves the strip's surface.

use rustc_hash::FxHashSet;

use super::{Face, draft::Draft};

/// How suddenly the model has to leave the surface of a face at its border. It is the change of the
/// bend there, compared with the most that a strip can hide. That depends on how far the strip
/// reaches from the border, and on how exact the samples are. Strips of smooth shapes come to less
/// than 1000, and nearly all true faces to more than 9000.
const SUDDEN: f64 = 1700.0;

/// How much of the smooth border of a face may look like that of a strip.
const SOME: f64 = 0.3;

/// A face counts as at least this much off, as a part of the samples' precision. Less is only luck.
const LEAST_OFF: f64 = 0.1;

/// With no more samples than this past its smooth border, a face is believed. It then has edges
/// nearly all around, and the few samples lie in a corner between two of them.
const LEAST_PAST: u32 = 8;

impl Draft<'_> {
    /// Whether `face`, which has these `samples`, is only a strip.
    pub(super) fn is_strip(&self, face: &Face, samples: &[u32]) -> bool {
        let inside = FxHashSet::from_iter(samples.iter().copied());
        let mut smooth_border = 0.0;
        for &sample in samples {
            for next in self.samples.next_to(sample) {
                if !inside.contains(&next) && self.samples.is_smooth(sample, next) {
                    smooth_border += self.samples.areas[sample as usize].sqrt();
                }
            }
        }
        // Edges end a face for certain.
        if smooth_border == 0.0 {
            return false;
        }
        // How far the face reaches from its smooth border. This is not how narrow it is: a bevel can
        // have edges along its sides, and be smooth only at its ends, which are far apart.
        let depth = face.area / smooth_border;
        let beyond = self.samples.past_border(samples, |s| inside.contains(&s));
        // A strip grows until it is as far off as it may be. A true face stays closer.
        let hidden = face.off.max(LEAST_OFF * self.samples.precision);
        let (mut past, mut slow) = (0, 0);
        for (sample, far) in beyond {
            let off = face
                .surface
                .distance(self.samples.points[sample as usize])
                .abs();
            // Nearer to the border, the distance is too small to say how the model bends. What is
            // still on the surface is at an edge, where it is unclear which way the model faces.
            if far < self.samples.net.voxel || off <= hidden {
                continue;
            }
            let change = 2.0 * off / (far * far);
            past += 1;
            if change * depth * depth < SUDDEN * hidden {
                slow += 1;
            }
        }
        past > LEAST_PAST && f64::from(slow) > SOME * f64::from(past)
    }
}

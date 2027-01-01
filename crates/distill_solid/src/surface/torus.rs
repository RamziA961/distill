//! Tori, which are rings, such as the round fillet around a post.

use glam::{DVec2, DVec3};

use super::Axis;
use crate::{
    fit::{Adjustable, circle, common_axis},
    samples::Patch,
};

/// The surface of a ring. A round fillet around a post is a part of one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Torus {
    /// Its point is the middle of the ring.
    pub axis: Axis,
    /// How far the middle of the tube is from the axis.
    pub ring: f64,
    /// The radius of the tube.
    pub tube: f64,
}

impl Torus {
    pub(super) fn guess(patch: &Patch) -> Option<Self> {
        let (point, direction) = common_axis(&patch.points, &patch.normals)?;
        Self::around(Axis { point, direction }, &patch.points)
    }

    pub(super) fn around(axis: Axis, points: &[DVec3]) -> Option<Self> {
        let (center, tube) = circle(&axis.half_plane(points))?;
        // A ring with its middle on the axis is a ball.
        (center.x > 1e-3 * tube).then(|| Self {
            axis: Axis {
                point: axis.point + center.y * axis.direction,
                ..axis
            },
            ring: center.x,
            tube,
        })
    }

    pub(super) fn normal(&self, point: DVec3) -> DVec3 {
        let seen = self.axis.see(point);
        let from_tube = (seen.radius - self.ring) * seen.out + seen.along * self.axis.direction;
        from_tube.normalize_or(seen.out)
    }

    pub(super) fn rounded(self, to: f64) -> Self {
        Self {
            axis: self.axis.rounded(to),
            ring: super::round(self.ring, to),
            tube: super::round(self.tube, to),
        }
    }
}

impl Adjustable<7> for Torus {
    fn distance(&self, point: DVec3) -> f64 {
        let seen = self.axis.see(point);
        DVec2::new(seen.radius - self.ring, seen.along).length() - self.tube
    }

    fn adjusted(&self, by: &[f64; 7]) -> Self {
        let axis = self.axis.adjusted([by[0], by[1], by[2], by[3]]);
        Self {
            axis: Axis {
                point: axis.point + by[4] * axis.direction,
                ..axis
            },
            ring: self.ring + by[5],
            tube: self.tube + by[6],
        }
    }
}

//! Cylinders, such as the side of a hole or a post.

use glam::{DVec2, DVec3};

use super::Axis;
use crate::{
    fit::{Adjustable, circle, directions},
    samples::Patch,
};

/// The side of a round rod or hole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cylinder {
    pub axis: Axis,
    pub radius: f64,
}

impl Cylinder {
    pub(super) fn guess(patch: &Patch) -> Option<Self> {
        // It faces straight away from its axis everywhere.
        let [direction, ..] = directions(patch.normals.iter().copied());
        let (x, y) = direction.any_orthonormal_pair();
        let middle = patch.middle();
        let across: Vec<DVec2> = (patch.points.iter())
            .map(|point| DVec2::new((*point - middle).dot(x), (*point - middle).dot(y)))
            .collect();
        let (center, radius) = circle(&across)?;
        let point = middle + center.x * x + center.y * y;
        let axis = Axis { point, direction };
        Some(Self { axis, radius })
    }

    pub(super) fn around(axis: Axis, points: &[DVec3]) -> Self {
        let radii = points.iter().map(|point| axis.see(*point).radius);
        Self {
            axis,
            radius: radii.sum::<f64>() / points.len() as f64,
        }
    }

    pub(super) fn normal(&self, point: DVec3) -> DVec3 {
        self.axis.see(point).out
    }

    pub(super) fn rounded(self, to: f64) -> Self {
        Self {
            radius: super::round(self.radius, to),
            ..self
        }
    }
}

impl Adjustable<5> for Cylinder {
    fn distance(&self, point: DVec3) -> f64 {
        self.axis.see(point).radius - self.radius
    }

    fn adjusted(&self, by: &[f64; 5]) -> Self {
        Self {
            axis: self.axis.adjusted([by[0], by[1], by[2], by[3]]),
            radius: self.radius + by[4],
        }
    }
}

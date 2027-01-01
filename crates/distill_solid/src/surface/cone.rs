//! Cones, such as the bevel around a hole.

use std::f64::consts::FRAC_PI_2;

use glam::DVec3;

use super::Axis;
use crate::{
    fit::{Adjustable, common_point, directions, line},
    samples::Patch,
};

/// Anything closer to a cylinder or to a plane than this is taken for one, in radians.
const LEAST_ANGLE: f64 = 1e-3;

/// The side of a cone. A bevel around a hole is one, for example.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cone {
    /// It points to where the cone gets wider.
    pub axis: Axis,
    /// The radius at the axis's point. The tip can be very far away, so it does not describe a
    /// cone well.
    pub radius: f64,
    /// The angle between the axis and the side, in radians.
    pub angle: f64,
}

impl Cone {
    /// The point where the radius is 0.
    pub fn tip(&self) -> DVec3 {
        self.axis.point - self.radius / self.angle.tan() * self.axis.direction
    }

    pub(super) fn guess(patch: &Patch) -> Option<Self> {
        // Its normals all lean by the same angle, so their ends lie on a circle around the axis.
        let mean = patch.normals.iter().sum::<DVec3>() / patch.normals.len() as f64;
        let [direction, ..] = directions(patch.normals.iter().map(|normal| *normal - mean));
        let tip = common_point(&patch.points, &patch.normals)?;
        let axis = Axis {
            point: tip,
            direction,
        };
        Self::around(axis, &patch.points)
    }

    pub(super) fn around(axis: Axis, points: &[DVec3]) -> Option<Self> {
        // The axis can be that of another face, far past the tip.
        let axis = axis.near(points.iter().sum::<DVec3>() / points.len() as f64);
        // Seen along the axis, the side is a straight line.
        let across = axis.half_plane(points);
        let (radius, widening) = line(across.iter().map(|seen| (seen.y, seen.x)))?;
        let angle = widening.abs().atan();
        let is_cone = (LEAST_ANGLE..FRAC_PI_2 - LEAST_ANGLE).contains(&angle);
        (is_cone && radius > 0.0).then(|| Self {
            axis: Axis {
                direction: axis.direction * widening.signum(),
                ..axis
            },
            radius,
            angle,
        })
    }

    /// The same cone, described by the place where its radius is a multiple of `to`, and with an
    /// angle of whole degrees if it nearly is already.
    pub(super) fn rounded(self, to: f64) -> Self {
        let degrees = self.angle.to_degrees();
        let whole = if (degrees - degrees.round()).abs() < 1e-3 {
            degrees.round().to_radians()
        } else {
            self.angle
        };
        let radius = super::round(self.radius, to).max(to);
        let along = (radius - self.radius) / whole.tan();
        Self {
            axis: Axis {
                point: self.axis.point + along * self.axis.direction,
                ..self.axis
            },
            radius,
            angle: whole,
        }
    }

    pub(super) fn normal(&self, point: DVec3) -> DVec3 {
        let (sin, cos) = self.angle.sin_cos();
        self.axis.see(point).out * cos - self.axis.direction * sin
    }
}

impl Adjustable<6> for Cone {
    fn distance(&self, point: DVec3) -> f64 {
        let (sin, cos) = self.angle.sin_cos();
        let seen = self.axis.see(point);
        (seen.radius - self.radius) * cos - seen.along * sin
    }

    fn adjusted(&self, by: &[f64; 6]) -> Self {
        Self {
            axis: self.axis.adjusted([by[0], by[1], by[2], by[3]]),
            radius: self.radius + by[4],
            angle: self.angle + by[5],
        }
    }
}

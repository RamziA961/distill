//! The axis of a round surface, and where points are as seen from it.

use glam::{DVec2, DVec3};

/// A line that something is round about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    /// A point on the line.
    pub point: DVec3,
    /// The direction of the line, whose length is 1.
    pub direction: DVec3,
}

/// A point as seen from an axis.
pub(super) struct Seen {
    /// How far the point is from the axis.
    pub radius: f64,
    /// How far along the axis it is, from the axis's own point.
    pub along: f64,
    /// The direction from the axis to the point. Its length is 1.
    pub out: DVec3,
}

impl Axis {
    pub(super) fn see(&self, point: DVec3) -> Seen {
        let from = point - self.point;
        let along = from.dot(self.direction);
        let out = from - along * self.direction;
        let radius = out.length();
        Seen {
            radius,
            along,
            // On the axis itself, every direction is as good.
            out: if radius > 1e-12 {
                out / radius
            } else {
                self.direction.any_orthonormal_vector()
            },
        }
    }

    /// Each of `points` in the half-plane that turns around the axis: how far it is from the axis,
    /// and how far along.
    pub(super) fn half_plane(&self, points: &[DVec3]) -> Vec<DVec2> {
        (points.iter())
            .map(|point| {
                let seen = self.see(*point);
                DVec2::new(seen.radius, seen.along)
            })
            .collect()
    }

    /// Whether something round about this axis can face along `normal` at `point`. It never faces to
    /// the side, around the axis.
    pub(crate) fn can_face(&self, point: DVec3, normal: DVec3) -> bool {
        /// The most that it may seem to face to the side, as the sine of the angle.
        const SIDEWAYS: f64 = 0.02;
        let side = self.direction.cross(self.see(point).out);
        side.dot(normal).abs() < SIDEWAYS
    }

    /// Whether `other` is the same line, if its point is only known to within `precision`.
    pub(crate) fn is_same_line(&self, other: &Self, precision: f64) -> bool {
        self.direction.cross(other.direction).length() < 1e-6
            && self.see(other.point).radius < precision
    }

    /// The same line, described by its point nearest to `middle`. Numbers such as the radius of a
    /// cone are then those near the points that it was fitted to.
    pub(super) fn near(self, middle: DVec3) -> Self {
        Self {
            point: self.point + self.see(middle).along * self.direction,
            ..self
        }
    }

    /// The axis tilted by the first two numbers, in radians, and moved sideways by the others.
    pub(super) fn adjusted(self, by: [f64; 4]) -> Self {
        let (x, y) = self.direction.any_orthonormal_pair();
        Self {
            point: self.point + by[2] * x + by[3] * y,
            direction: (self.direction + by[0] * x + by[1] * y).normalize(),
        }
    }

    pub(super) fn straightened(self) -> Self {
        Self {
            direction: super::straight(self.direction),
            ..self
        }
    }

    pub(super) fn rounded(self, to: f64) -> Self {
        Self {
            point: DVec3::from_array(self.point.to_array().map(|x| super::round(x, to))),
            ..self
        }
    }
}

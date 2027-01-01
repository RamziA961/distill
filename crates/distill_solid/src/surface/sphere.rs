//! Spheres, such as the end of a ball-nosed hole.

use glam::DVec3;
use nalgebra::Vector4;

use crate::{
    fit::{Adjustable, least_squares},
    samples::Patch,
};

/// The surface of a ball.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sphere {
    pub center: DVec3,
    pub radius: f64,
}

impl Sphere {
    pub(super) fn guess(patch: &Patch) -> Option<Self> {
        // |p - c|² = r² becomes an equation without squares of what is asked for, if r² - |c|² is
        // taken as a number of its own.
        let middle = patch.middle();
        let rows = patch.points.iter().map(|point| {
            let point = *point - middle;
            let twice = 2.0 * point;
            let row = Vector4::new(twice.x, twice.y, twice.z, 1.0);
            (row, point.length_squared())
        });
        let found = least_squares(rows)?;
        let center = DVec3::new(found.x, found.y, found.z);
        let squared = found.w + center.length_squared();
        (squared > 0.0).then(|| Self {
            center: middle + center,
            radius: squared.sqrt(),
        })
    }

    pub(super) fn normal(&self, point: DVec3) -> DVec3 {
        (point - self.center).normalize_or(DVec3::Y)
    }

    pub(super) fn rounded(self, to: f64) -> Self {
        Self {
            center: DVec3::from_array(self.center.to_array().map(|x| super::round(x, to))),
            radius: super::round(self.radius, to),
        }
    }
}

impl Adjustable<4> for Sphere {
    fn distance(&self, point: DVec3) -> f64 {
        point.distance(self.center) - self.radius
    }

    fn adjusted(&self, by: &[f64; 4]) -> Self {
        Self {
            center: self.center + DVec3::new(by[0], by[1], by[2]),
            radius: self.radius + by[3],
        }
    }
}

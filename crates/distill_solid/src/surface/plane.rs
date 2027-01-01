//! Planes, for the flat sides of a model.

use glam::DVec3;

use crate::{fit::Adjustable, samples::Patch};

/// A flat surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    /// The direction that it faces. Its length is 1.
    pub normal: DVec3,
    /// How far it is from the origin, in that direction.
    pub offset: f64,
}

impl Plane {
    pub(super) fn guess(patch: &Patch) -> Option<Self> {
        let normal = patch.normals.iter().sum::<DVec3>().try_normalize()?;
        Some(Self {
            normal,
            offset: normal.dot(patch.middle()),
        })
    }

    pub(super) fn normal(&self, _point: DVec3) -> DVec3 {
        self.normal
    }

    pub(super) fn straightened(self, points: &[DVec3]) -> Self {
        let normal = super::straight(self.normal);
        let offsets = points.iter().map(|point| normal.dot(*point));
        Self {
            normal,
            offset: offsets.sum::<f64>() / points.len() as f64,
        }
    }

    pub(super) fn rounded(self, to: f64) -> Self {
        Self {
            offset: super::round(self.offset, to),
            ..self
        }
    }
}

impl Adjustable<3> for Plane {
    fn distance(&self, point: DVec3) -> f64 {
        self.normal.dot(point) - self.offset
    }

    fn adjusted(&self, by: &[f64; 3]) -> Self {
        let (x, y) = self.normal.any_orthonormal_pair();
        Self {
            normal: (self.normal + by[0] * x + by[1] * y).normalize(),
            offset: self.offset + by[2],
        }
    }
}

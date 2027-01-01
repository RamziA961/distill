//! The kinds of surface that a face can lie on.
//!
//! Each kind has a module, which says how far a point is from it, and how to fit it to points. Finding
//! and joining faces only needs [`Surface`] and [`Kind`]. The numbers of one kind matter only where
//! the kinds differ, such as in a file.

mod axis;
mod cone;
mod cylinder;
mod plane;
mod sphere;
mod torus;

pub use axis::Axis;
pub use cone::Cone;
pub use cylinder::Cylinder;
pub use plane::Plane;
pub use sphere::Sphere;
pub use torus::Torus;

use glam::DVec3;

use crate::{fit::refined, samples::Patch};

/// A surface that faces of the model can lie on. It goes on past them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    Plane(Plane),
    Sphere(Sphere),
    Cylinder(Cylinder),
    Cone(Cone),
    Torus(Torus),
}

/// A kind of surface. They are in order, from the simplest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Plane,
    Sphere,
    Cylinder,
    Cone,
    Torus,
}

impl Kind {
    /// The kinds that are round about an axis.
    const ROUND: [Self; 3] = [Self::Cylinder, Self::Cone, Self::Torus];

    /// Each kind that is round about an axis, with each of `axes`, from the simplest kind.
    pub fn about(axes: &[Axis]) -> impl Iterator<Item = (Self, Axis)> {
        (Self::ROUND.into_iter()).flat_map(|kind| axes.iter().map(move |axis| (kind, *axis)))
    }
}

/// Calls the same method of whichever kind of surface `$surface` is.
macro_rules! each_kind {
    ($surface:expr, $kind:ident => $call:expr) => {
        match $surface {
            Surface::Plane($kind) => $call,
            Surface::Sphere($kind) => $call,
            Surface::Cylinder($kind) => $call,
            Surface::Cone($kind) => $call,
            Surface::Torus($kind) => $call,
        }
    };
}

impl Surface {
    /// The distance from `point`. It is negative inside of something round, and behind a plane.
    pub fn distance(&self, point: DVec3) -> f64 {
        use crate::fit::Adjustable;
        each_kind!(self, kind => kind.distance(point))
    }

    /// The point of the surface that is nearest to `point`.
    pub fn nearest(&self, point: DVec3) -> DVec3 {
        point - self.distance(point) * self.normal(point)
    }

    /// The direction in which [`distance`](Self::distance) grows at `point`. Its length is 1.
    pub fn normal(&self, point: DVec3) -> DVec3 {
        each_kind!(self, kind => kind.normal(point))
    }

    /// The axis that the surface is round about. A plane has none, and a sphere has no particular
    /// one.
    pub fn axis(&self) -> Option<Axis> {
        match self {
            Self::Plane(_) | Self::Sphere(_) => None,
            Self::Cylinder(cylinder) => Some(cylinder.axis),
            Self::Cone(cone) => Some(cone.axis),
            Self::Torus(torus) => Some(torus.axis),
        }
    }

    /// A first guess at the surface of this `kind` that `patch` lies on, if there is one.
    pub(crate) fn guess(kind: Kind, patch: &Patch) -> Option<Self> {
        match kind {
            Kind::Plane => Plane::guess(patch).map(Self::Plane),
            Kind::Sphere => Sphere::guess(patch).map(Self::Sphere),
            Kind::Cylinder => Cylinder::guess(patch).map(Self::Cylinder),
            Kind::Cone => Cone::guess(patch).map(Self::Cone),
            Kind::Torus => Torus::guess(patch).map(Self::Torus),
        }
    }

    /// The surface of this `kind` around `axis` that is nearest to `points`.
    pub(crate) fn around(kind: Kind, axis: Axis, points: &[DVec3]) -> Option<Self> {
        match kind {
            Kind::Plane | Kind::Sphere => None,
            Kind::Cylinder => Some(Self::Cylinder(Cylinder::around(axis, points))),
            Kind::Cone => Cone::around(axis, points).map(Self::Cone),
            Kind::Torus => Torus::around(axis, points).map(Self::Torus),
        }
    }

    /// The surface of the same kind that is nearest to `points`, if this one is close to it.
    pub(crate) fn refined(self, points: &[DVec3]) -> Self {
        self.refined_until(points, 1e-9)
    }

    /// Nearly the same as [`refined`](Self::refined), but much faster.
    pub(crate) fn roughly_refined(self, points: &[DVec3]) -> Self {
        self.refined_until(points, 1e-2)
    }

    fn refined_until(self, points: &[DVec3], gain: f64) -> Self {
        match self {
            Self::Plane(plane) => Self::Plane(refined(plane, points, gain)),
            Self::Sphere(sphere) => Self::Sphere(refined(sphere, points, gain)),
            Self::Cylinder(cylinder) => Self::Cylinder(refined(cylinder, points, gain)),
            Self::Cone(cone) => Self::Cone(refined(cone, points, gain)),
            Self::Torus(torus) => Self::Torus(refined(torus, points, gain)),
        }
    }

    /// The same surface with round numbers, such as a radius of 6 instead of 5.99998, if it fits
    /// `points` as well. People choose round numbers, so these are more likely to be the true ones.
    /// The coarsest that are tried are about as coarse as `size`. `precision` is how exact the points
    /// are.
    pub(crate) fn tidied(self, points: &[DVec3], size: f64, precision: f64) -> Self {
        let before = Fit::of(&self, points);
        let coarsest = 10_f64.powf(size.log10().floor());
        let straight = self.straightened(points);
        ([coarsest, 1e-1 * coarsest, 1e-2 * coarsest, 1e-3 * coarsest].into_iter())
            .map(|to| straight.rounded(to, points))
            .chain([straight])
            .find(|surface| Fit::of(surface, points).is_as_good_as(before, precision))
            .unwrap_or(self)
    }

    /// The same surface along an axis of the model, if it nearly is already.
    fn straightened(self, points: &[DVec3]) -> Self {
        match self {
            Self::Plane(plane) => Self::Plane(plane.straightened(points)),
            Self::Sphere(_) => self,
            Self::Cylinder(Cylinder { axis, .. })
            | Self::Cone(Cone { axis, .. })
            | Self::Torus(Torus { axis, .. }) => {
                Self::around(self.kind(), axis.straightened(), points).unwrap_or(self)
            }
        }
    }

    /// The same surface with its numbers rounded to multiples of `to`.
    fn rounded(self, to: f64, points: &[DVec3]) -> Self {
        let around = |axis: Axis| Self::around(self.kind(), axis.rounded(to), points);
        match self {
            Self::Plane(plane) => Self::Plane(plane.rounded(to)),
            Self::Sphere(sphere) => Self::Sphere(sphere.rounded(to)),
            Self::Cylinder(Cylinder { axis, .. })
            | Self::Cone(Cone { axis, .. })
            | Self::Torus(Torus { axis, .. }) => match around(axis) {
                Some(Self::Cylinder(cylinder)) => Self::Cylinder(cylinder.rounded(to)),
                Some(Self::Cone(cone)) => Self::Cone(cone.rounded(to)),
                Some(Self::Torus(torus)) => Self::Torus(torus.rounded(to)),
                Some(other) => other,
                None => self,
            },
        }
    }

    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::Plane(_) => Kind::Plane,
            Self::Sphere(_) => Kind::Sphere,
            Self::Cylinder(_) => Kind::Cylinder,
            Self::Cone(_) => Kind::Cone,
            Self::Torus(_) => Kind::Torus,
        }
    }
}

/// How well a surface fits some points.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fit {
    /// The distance of the points from it, as the root of the mean square.
    pub usual: f64,
    /// The distance of the furthest point.
    pub most: f64,
}

impl Fit {
    /// Measures how far `points` are from `surface`.
    pub fn of(surface: &Surface, points: &[DVec3]) -> Self {
        let (sum, most) = points.iter().fold((0.0, 0.0_f64), |(sum, most), point| {
            let distance = surface.distance(*point).abs();
            (sum + distance * distance, most.max(distance))
        });
        Self {
            usual: (sum / points.len() as f64).sqrt(),
            most,
        }
    }

    /// Whether a surface that fits like this is as likely to be the right one as one that fits
    /// like `other`. `precision` is how exact the points are.
    pub fn is_as_good_as(self, other: Self, precision: f64) -> bool {
        // Two fits that differ by less than this are both perfect.
        let nothing = 0.02 * precision;
        self.usual <= 1.15 * other.usual + nothing && self.most <= 1.3 * other.most + 2.0 * nothing
    }
}

/// `number` as a multiple of `to`.
fn round(number: f64, to: f64) -> f64 {
    // Dividing by a whole number gives the float that is nearest to, say, 0.3.
    if to < 1.0 {
        let parts = (1.0 / to).round();
        (number * parts).round() / parts
    } else {
        (number / to).round() * to
    }
}

/// `direction`, or the axis of the model that it nearly points along.
pub(crate) fn straight(direction: DVec3) -> DVec3 {
    /// The most that it may differ from the axis, as the sine of the angle between them.
    const NEARLY: f64 = 3e-3;
    (DVec3::AXES.into_iter())
        .find(|axis| direction.cross(*axis).length() < NEARLY)
        .map_or(direction, |axis| axis * direction.dot(axis).signum())
}

#[cfg(test)]
mod tests;

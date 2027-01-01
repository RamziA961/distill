//! Finds the point where several surfaces meet.

use glam::DVec3;
use nalgebra::{Matrix3, SymmetricEigen, Vector3};

use crate::{solid::Curve, surface::Surface};

/// Two surfaces that face more alike than this where they meet touch each other, and do not cut
/// through each other. It is the cosine of the angle, which is 12 degrees.
const TOUCHING: f64 = 0.978;

/// How much facing the same way counts beside lying on both surfaces, in voxels. Two surfaces that
/// were fitted never touch exactly, and then lying on both of them matters more.
const FACING: f64 = 0.06;

/// The same, to find the point where two surfaces are most alike.
const FACING_FIRST: f64 = 1000.0;

/// The most times that the point is moved.
const MOVES: usize = 40;

/// The surfaces that meet at a place.
#[derive(Clone)]
pub(super) struct Meeting {
    pub surfaces: Vec<Surface>,
    /// The pairs that only touch each other there.
    touching: Vec<[Surface; 2]>,
    /// The curves along which some of them touch, if those are known.
    seams: Vec<Curve>,
    /// How much facing the same way counts beside lying on both surfaces, in model units.
    facing: f64,
    voxel: f64,
}

impl Meeting {
    /// The meeting along an edge, which goes through `places`. Two of the surfaces only touch if
    /// they do so at most of these.
    pub fn along(places: &[DVec3], surfaces: Vec<Surface>, voxel: f64) -> Self {
        let touching = (surfaces.iter().enumerate())
            .flat_map(|(i, one)| surfaces[i + 1..].iter().map(move |other| [*one, *other]))
            .filter(|[one, other]| {
                let touches = |place: &&DVec3| facing([one, other], **place) > TOUCHING;
                2 * places.iter().filter(touches).count() > places.len()
            })
            .collect();
        Self {
            surfaces,
            touching,
            seams: Vec::new(),
            facing: FACING * voxel,
            voxel,
        }
    }

    /// The meeting in a single point near `place`. If there are only two surfaces, it is where they
    /// are most alike, also if they do not touch there after all.
    pub fn in_point(place: DVec3, surfaces: Vec<Surface>, voxel: f64) -> Self {
        let mut meeting = Self::along(&[place], surfaces, voxel);
        if meeting.surfaces.len() == 2 {
            meeting.facing = FACING_FIRST * voxel;
        }
        meeting
    }

    /// The same, where the point also has to be on all of `seams`. Where several faces touch each
    /// other, their surfaces hardly say where it is, but the seams between them do.
    pub fn with_seams(mut self, seams: Vec<Curve>) -> Self {
        self.seams = seams;
        self
    }

    /// The same, where all of the surfaces are taken to cut through each other.
    pub fn cutting(&self) -> Self {
        Self {
            touching: Vec::new(),
            ..self.clone()
        }
    }

    /// Whether any of the surfaces only touch.
    pub fn is_smooth(&self) -> bool {
        !self.touching.is_empty()
    }

    /// The point nearest to `start` that lies on all of the surfaces. Where two only touch, it is
    /// where they face the same way.
    pub fn near(&self, start: DVec3) -> DVec3 {
        let mut point = start;
        for _ in 0..MOVES {
            let by = self.move_towards(point);
            point -= by.clamp_length_max(0.5 * self.voxel);
            if by.length() < 1e-9 * self.voxel {
                break;
            }
        }
        point
    }

    /// The distance from `point` to the furthest of the surfaces.
    pub fn off(&self, point: DVec3) -> f64 {
        (self.surfaces.iter())
            .map(|surface| surface.distance(point).abs())
            .fold(0.0, f64::max)
    }

    /// How far `point` still is from where it should be: the shortest way there that fits all the
    /// conditions best, which are taken to be straight near the point.
    fn move_towards(&self, point: DVec3) -> DVec3 {
        let mut matrix = Matrix3::zeros();
        let mut values = Vector3::zeros();
        let mut add = |slope: DVec3, off: f64| {
            let slope: Vector3<f64> = slope.to_array().into();
            matrix += slope * slope.transpose();
            values += slope * off;
        };
        for surface in &self.surfaces {
            add(surface.normal(point), surface.distance(point));
        }
        for seam in &self.seams {
            if let Some((nearest, along)) = seam.nearest(point) {
                let (one, other) = along.any_orthonormal_pair();
                add(one, one.dot(point - nearest));
                add(other, other.dot(point - nearest));
            }
        }
        let small = 1e-4 * self.voxel;
        for pair in &self.touching {
            let turned = |point: DVec3| {
                let [one, other] = pair.each_ref().map(|surface| surface.normal(point));
                self.facing * one.cross(other)
            };
            // How each part of the turn changes along each axis.
            let slopes = DVec3::AXES.map(|axis| {
                (turned(point + small * axis) - turned(point - small * axis)) / (2.0 * small)
            });
            let now = turned(point);
            for part in 0..3 {
                add(
                    DVec3::from_array(slopes.map(|slope| slope[part])),
                    now[part],
                );
            }
        }
        let found = SymmetricEigen::new(matrix);
        let largest = found.eigenvalues.max();
        (0..3)
            // Along the others the point can move freely, as along the edge between two faces.
            .filter(|i| found.eigenvalues[*i] > 1e-7 * largest)
            .map(|i| {
                let way = found.eigenvectors.column(i).into_owned();
                DVec3::from_array((way * (way.dot(&values) / found.eigenvalues[i])).into())
            })
            .sum()
    }
}

/// How much two surfaces face along the same line at `place`: 1 if they do, and 0 if one is square
/// to the other.
pub(super) fn facing(pair: [&Surface; 2], place: DVec3) -> f64 {
    let [one, other] = pair.map(|surface| surface.normal(place));
    one.dot(other).abs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::{Axis, Cylinder, Plane};

    fn plane(normal: DVec3, offset: f64) -> Surface {
        Surface::Plane(Plane { normal, offset })
    }

    fn cylinder(direction: DVec3, radius: f64) -> Surface {
        let point = DVec3::ZERO;
        Surface::Cylinder(Cylinder {
            axis: Axis { point, direction },
            radius,
        })
    }

    fn meet(surfaces: &[Surface], start: DVec3) -> DVec3 {
        Meeting::along(&[start], surfaces.to_vec(), 0.3).near(start)
    }

    #[test]
    fn three_planes_meet_at_a_corner() {
        let sides = [
            plane(DVec3::X, 1.0),
            plane(DVec3::Y, 2.0),
            plane(DVec3::Z, 3.0),
        ];
        let corner = meet(&sides, DVec3::new(1.2, 1.9, 3.1));
        assert!(corner.distance(DVec3::new(1.0, 2.0, 3.0)) < 1e-9);
    }

    #[test]
    fn two_planes_meet_at_the_nearest_point_of_their_edge() {
        let sides = [plane(DVec3::X, 1.0), plane(DVec3::Y, 2.0)];
        let point = meet(&sides, DVec3::new(1.2, 1.9, 7.0));
        assert!(point.distance(DVec3::new(1.0, 2.0, 7.0)) < 1e-9);
    }

    #[test]
    fn a_plane_touches_a_cylinder_along_a_line() {
        let surfaces = [plane(DVec3::X, 5.0), cylinder(DVec3::Z, 5.0)];
        let point = meet(&surfaces, DVec3::new(4.9, 0.3, 2.0));
        assert!(point.distance(DVec3::new(5.0, 0.0, 2.0)) < 1e-6, "{point}");
    }

    /// There, both cylinders face the same way, so their surfaces alone do not say where it is.
    #[test]
    fn two_equal_bores_cross_at_a_point() {
        let bores = [cylinder(DVec3::Z, 6.0), cylinder(DVec3::X, 6.0)];
        let point = meet(&bores, DVec3::new(0.2, 5.9, -0.1));
        assert!(point.distance(DVec3::new(0.0, 6.0, 0.0)) < 1e-6, "{point}");
    }
}

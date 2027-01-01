//! Measures how a surface bends around a point, to tell which kind of surface it can be.
//!
//! Every smooth surface bends the most in one direction, and the least across it. A cylinder is
//! straight along its axis, for example, and a ball bends the same in every direction.

use glam::DVec3;
use nalgebra::{Matrix2, SymmetricEigen, Vector3};

use crate::{fit::least_squares, samples::Patch, surface::Kind};

/// Two bends that differ by less than this part of the larger one can be the same.
const ALIKE: f64 = 0.1;

/// The kinds of surface that `patch` can be a part of, from the simplest. `precision` is how exact
/// its points are. The first point of the patch has to be near its middle.
pub(super) fn possible_kinds(patch: &Patch, precision: f64) -> &'static [Kind] {
    let Some([least, most]) = bends(patch) else {
        return &[
            Kind::Plane,
            Kind::Sphere,
            Kind::Cylinder,
            Kind::Cone,
            Kind::Torus,
        ];
    };
    let from = patch.points[0];
    let reach = patch
        .points
        .iter()
        .map(|p| p.distance(from))
        .fold(0.0, f64::max);
    // How far the patch rises out of a plane, at most.
    let rise = 0.5 * most.abs() * reach * reach;
    if rise < 0.5 * precision {
        // Nearly flat, so nothing else can be told from it.
        &[Kind::Plane]
    } else if least.abs() < ALIKE * most.abs() {
        // Straight in one direction. A ring bends like this at its top and bottom.
        &[Kind::Plane, Kind::Cylinder, Kind::Cone, Kind::Torus]
    } else if (most - least).abs() < ALIKE * most.abs() {
        &[Kind::Plane, Kind::Sphere, Kind::Torus]
    } else {
        &[Kind::Plane, Kind::Torus]
    }
}

/// The least and the most that the surface bends at the first point of `patch`. This is 1 divided
/// by the radius of a circle that bends as much, and negative if it bends the other way.
fn bends(patch: &Patch) -> Option<[f64; 2]> {
    let (point, normal) = (patch.points[0], patch.normals[0]);
    let (x, y) = normal.any_orthonormal_pair();
    // Going along the surface, the normal turns. That it turns by the same amount to the side of
    // x when going along y, and the other way around, leaves three numbers to find.
    let rows = (patch.points.iter().zip(&patch.normals)).flat_map(|(at, facing)| {
        let along = |vector: DVec3| (vector.dot(x), vector.dot(y));
        let (u, v) = along(*at - point);
        let (turn_u, turn_v) = along(*facing - normal);
        [
            (Vector3::new(u, v, 0.0), turn_u),
            (Vector3::new(0.0, u, v), turn_v),
        ]
    });
    let found = least_squares(rows)?;
    let bends = SymmetricEigen::new(Matrix2::new(found.x, found.y, found.y, found.z)).eigenvalues;
    let (one, other) = (bends.x, bends.y);
    Some(if one.abs() < other.abs() {
        [one, other]
    } else {
        [other, one]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A patch of the surface z = a x² + b y², which bends by 2a along x and 2b along y.
    fn bowl(a: f64, b: f64) -> Patch {
        let mut steps: Vec<(f64, f64)> = (-2..=2)
            .flat_map(|x| (-2..=2).map(move |y| (0.1 * f64::from(x), 0.1 * f64::from(y))))
            .collect();
        steps.sort_by(|a, b| a.0.hypot(a.1).total_cmp(&b.0.hypot(b.1)));
        Patch {
            points: (steps.iter())
                .map(|(x, y)| DVec3::new(*x, *y, a * x * x + b * y * y))
                .collect(),
            normals: (steps.iter())
                .map(|(x, y)| DVec3::new(-2.0 * a * x, -2.0 * b * y, 1.0).normalize())
                .collect(),
        }
    }

    #[test]
    fn the_bends_are_measured() {
        let [least, most] = bends(&bowl(0.1, -0.25)).unwrap();
        assert!((least + 0.2).abs() < 1e-2, "{least}");
        assert!((most - 0.5).abs() < 1e-2, "{most}");
    }

    #[test]
    fn a_bend_rules_kinds_out() {
        let kinds = |a, b| possible_kinds(&bowl(a, b), 1e-5);
        assert_eq!(kinds(0.0, 0.0), [Kind::Plane]);
        assert!(!kinds(0.2, 0.0).contains(&Kind::Sphere));
        assert!(!kinds(0.2, 0.2).contains(&Kind::Cylinder));
        assert_eq!(kinds(0.2, -0.1), [Kind::Plane, Kind::Torus]);
    }
}

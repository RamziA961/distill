//! Fits each kind of surface to points that lie on it.

use std::f64::consts::TAU;

use glam::DQuat;

use super::*;
use crate::fit::Adjustable;

/// A part of `surface`, as if cut out of a model: 15 by 15 points, made by `point` from two numbers
/// from 0 to 1. They are as exact as floats.
fn patch(surface: &Surface, point: impl Fn(f64, f64) -> DVec3) -> Patch {
    let points: Vec<DVec3> = (0..225)
        .map(|i| point(f64::from(i % 15) / 14.0, f64::from(i / 15) / 14.0))
        .map(|point| point.as_vec3().as_dvec3())
        .collect();
    let normals = points.iter().map(|point| surface.normal(*point)).collect();
    Patch { points, normals }
}

/// An axis that points nowhere in particular.
fn axis() -> Axis {
    Axis {
        point: DVec3::new(3.0, -2.0, 5.0),
        direction: DVec3::new(1.0, 2.0, -0.5).normalize(),
    }
}

/// A point around [`axis`].
fn around(radius: f64, turn: f64, along: f64) -> DVec3 {
    let axis = axis();
    let (x, y) = axis.direction.any_orthonormal_pair();
    let (sin, cos) = (turn * TAU).sin_cos();
    axis.point + radius * (cos * x + sin * y) + along * axis.direction
}

/// Guesses a surface from a part of `surface`, and checks that it is the same one.
fn assert_found(surface: Surface, point: impl Fn(f64, f64) -> DVec3) {
    let patch = patch(&surface, point);
    let guess = Surface::guess(surface.kind(), &patch).expect("a guess");
    let found = guess.refined(&patch.points);
    let fit = Fit::of(&found, &patch.points);
    assert!(fit.most < 2e-6, "{found:?} is {} off", fit.most);
    for (point, normal) in patch.points.iter().zip(&patch.normals) {
        let facing = found.normal(*point).dot(*normal).abs();
        assert!(facing > 1.0 - 1e-6, "{found:?} faces another way");
    }
}

#[test]
fn a_plane_is_found() {
    let plane = Plane {
        normal: axis().direction,
        offset: 4.0,
    };
    let (x, y) = plane.normal.any_orthonormal_pair();
    assert_found(Surface::Plane(plane), |u, v| {
        plane.offset * plane.normal + 3.0 * u * x + 2.0 * v * y
    });
}

#[test]
fn a_sphere_is_found() {
    let center = axis().point;
    let sphere = Sphere {
        center,
        radius: 7.0,
    };
    assert_found(Surface::Sphere(sphere), |u, v| {
        center
            + 7.0 * (DQuat::from_rotation_x(0.4 * u) * DQuat::from_rotation_z(0.3 * v) * DVec3::Y)
    });
}

#[test]
fn a_cylinder_is_found() {
    let cylinder = Cylinder {
        axis: axis(),
        radius: 6.0,
    };
    assert_found(Surface::Cylinder(cylinder), |u, v| {
        around(6.0, 0.1 * u, 2.0 * v)
    });
}

#[test]
fn a_cone_is_found_and_knows_its_tip() {
    let cone = Cone {
        axis: axis(),
        radius: 6.0,
        angle: 0.5,
    };
    assert_found(Surface::Cone(cone), |u, v| {
        around(6.0 + 2.0 * v * 0.5_f64.tan(), 0.1 * u, 2.0 * v)
    });
    assert!(cone.distance(cone.tip()).abs() < 1e-12);
    assert!(axis().see(cone.tip()).radius < 1e-12);
}

#[test]
fn a_torus_is_found() {
    let torus = Torus {
        axis: axis(),
        ring: 9.0,
        tube: 3.0,
    };
    assert_found(Surface::Torus(torus), |u, v| {
        let (sin, cos) = (1.5 * v).sin_cos();
        around(9.0 + 3.0 * cos, 0.15 * u, 3.0 * sin)
    });
}

#[test]
fn numbers_become_round_only_if_they_fit_as_well() {
    let found = |radius: f64, tilt: f64| {
        let axis = Axis {
            point: DVec3::new(1.5, 0.0, -2.0),
            direction: DVec3::new(tilt, 1.0, 0.0).normalize(),
        };
        let cylinder = Surface::Cylinder(Cylinder { axis, radius });
        let (x, z) = axis.direction.any_orthonormal_pair();
        let patch = patch(&cylinder, |u, v| {
            let (sin, cos) = (0.5 * u * TAU).sin_cos();
            axis.point + radius * (cos * x + sin * z) + 5.0 * v * axis.direction
        });
        let guess = Surface::guess(Kind::Cylinder, &patch).unwrap();
        match guess
            .refined(&patch.points)
            .tidied(&patch.points, 0.3, 1e-4)
        {
            Surface::Cylinder(cylinder) => cylinder,
            other => panic!("{other:?}"),
        }
    };
    let round = found(6.0, 0.0);
    assert_eq!(round.radius, 6.0);
    assert_eq!(round.axis.direction.abs(), DVec3::Y);
    assert_eq!((round.axis.point.x, round.axis.point.z), (1.5, -2.0));
    // A real difference has to stay, however small.
    assert!((found(6.0013, 0.0).radius - 6.0013).abs() < 1e-5);
    assert!(found(6.0, 0.001).axis.direction.x.abs() > 9e-4);
}

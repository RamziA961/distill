//! Finds the faces of models whose distance is given by a formula.

mod free_shapes;
mod shapes;
mod sizes;
mod work;

use distill_core::Aabb;
use futures_lite::future::block_on;
use glam::{Vec2, Vec3};

use super::*;
use crate::{
    formulas::{
        Formula, bevelled, block, block_with_hole, box_of, cube, faces, faces_in, filleted, mesh,
        radius,
    },
    surface::Kind,
};

/// The faces of a model that has no others.
fn all_faces(distance: impl Fn(Vec3) -> f32 + Copy) -> Faces {
    let faces = faces(distance);
    let left = faces.unrecognised();
    assert!(left.is_empty(), "no face at {left:?}");
    faces
}

/// How many faces there are of each kind: planes, spheres, cylinders, cones and tori.
fn kinds(faces: &Faces) -> [usize; 5] {
    [
        Kind::Plane,
        Kind::Sphere,
        Kind::Cylinder,
        Kind::Cone,
        Kind::Torus,
    ]
    .map(|kind| {
        (faces.list().iter())
            .filter(|face| face.surface.kind() == kind)
            .count()
    })
}

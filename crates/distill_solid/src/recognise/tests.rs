//! Finds the faces of models whose distance is given by a formula.

mod free_shapes;
mod shapes;
mod sizes;
mod work;

use std::{convert::Infallible, f32::consts::FRAC_1_SQRT_2};

use distill_core::{Aabb, Field, SdfGrid, exact_mesh};
use futures_lite::future::block_on;
use glam::{Vec2, Vec3};

use super::*;
use crate::surface::Kind;

/// A model whose distance is given by a function.
struct Formula<F>(F);

impl<F: Fn(Vec3) -> f32> Distances for Formula<F> {
    type Error = Infallible;
    async fn at(&mut self, points: &[Vec3]) -> Result<Vec<f32>, Infallible> {
        Ok(points.iter().map(|point| self.0(*point)).collect())
    }
}

/// The exact mesh of a model within 24 of the origin, and how wide its voxels are.
fn mesh(distance: impl Fn(Vec3) -> f32) -> (TriangleMesh, f32) {
    mesh_within(24.0, distance)
}

fn mesh_within(reach: f32, distance: impl Fn(Vec3) -> f32) -> (TriangleMesh, f32) {
    mesh_in(Aabb::new(Vec3::splat(-reach), Vec3::splat(reach)), distance)
}

fn mesh_in(bounds: Aabb, distance: impl Fn(Vec3) -> f32) -> (TriangleMesh, f32) {
    let grid = SdfGrid::fit(&bounds, 96, 4).unwrap();
    let values: Vec<f32> = (grid.indices())
        .map(|voxel| distance(grid.voxel_center(voxel)))
        .collect();
    let field = Field::new(grid, &values).unwrap();
    let Ok(mesh) = block_on(exact_mesh(&field, &mut Formula(distance)));
    (mesh, grid.voxel_size)
}

fn faces(distance: impl Fn(Vec3) -> f32 + Copy) -> Faces {
    faces_within(24.0, distance)
}

fn faces_within(reach: f32, distance: impl Fn(Vec3) -> f32 + Copy) -> Faces {
    let (mesh, voxel) = mesh_within(reach, distance);
    let Ok(faces) = block_on(recognise(&mesh, voxel, &mut Formula(distance)));
    faces
}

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

fn box_of(p: Vec3, half: Vec3) -> f32 {
    let q = p.abs() - half;
    q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
}

/// How far `p` is from the y axis.
fn radius(p: Vec3) -> f32 {
    Vec2::new(p.x, p.z).length()
}

/// The larger one, but with a bevel of the width `by` where both are 0.
fn bevelled(a: f32, b: f32, by: f32) -> f32 {
    a.max(b).max((a + b + by) * FRAC_1_SQRT_2)
}

/// The smaller one, with a round fillet of the radius `r`.
fn filleted(a: f32, b: f32, r: f32) -> f32 {
    r.max(a.min(b)) - Vec2::new(r - a, r - b).max(Vec2::ZERO).length()
}

/// A block with a hole from top to bottom that has a bevel at its upper rim.
fn block(p: Vec3) -> f32 {
    block_with_hole(6.0, p)
}

fn block_with_hole(radius_of_hole: f32, p: Vec3) -> f32 {
    let hole = radius_of_hole - radius(p - Vec3::new(4.0, 0.0, -2.0));
    let block = box_of(p, Vec3::new(18.0, 8.0, 14.0));
    block.max(bevelled(hole, p.y - 8.0, 1.5).max(-8.0 - p.y))
}

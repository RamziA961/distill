//! Models for the tests, whose distance is given by a formula.

use std::{convert::Infallible, f32::consts::FRAC_1_SQRT_2};

use distill_core::{Aabb, Distances, Field, SdfGrid, TriangleMesh, exact_mesh};
use futures_lite::future::block_on;
use glam::{Vec2, Vec3};

use crate::{Checked, Faces, Problem, Solid, build, check, recognise};

/// A model whose distance is given by a function.
pub(crate) struct Formula<F>(pub F);

impl<F: Fn(Vec3) -> f32> Distances for Formula<F> {
    type Error = Infallible;
    async fn at(&mut self, points: &[Vec3]) -> Result<Vec<f32>, Infallible> {
        Ok(points.iter().map(|point| self.0(*point)).collect())
    }
}

/// The exact mesh of a model within 24 of the origin, and how wide its voxels are.
pub(crate) fn mesh(distance: impl Fn(Vec3) -> f32) -> (TriangleMesh, f32) {
    mesh_in(cube(24.0), distance)
}

pub(crate) fn mesh_in(bounds: Aabb, distance: impl Fn(Vec3) -> f32) -> (TriangleMesh, f32) {
    let grid = SdfGrid::fit(&bounds, 96, 4).unwrap();
    let values: Vec<f32> = (grid.indices())
        .map(|voxel| distance(grid.voxel_center(voxel)))
        .collect();
    let field = Field::new(grid, &values).unwrap();
    let Ok(mesh) = block_on(exact_mesh(&field, &mut Formula(distance)));
    (mesh, grid.voxel_size)
}

/// The faces of a model within 24 of the origin.
pub(crate) fn faces(distance: impl Fn(Vec3) -> f32 + Copy) -> Faces {
    faces_in(cube(24.0), distance)
}

pub(crate) fn faces_in(bounds: Aabb, distance: impl Fn(Vec3) -> f32 + Copy) -> Faces {
    let (mesh, voxel) = mesh_in(bounds, distance);
    let Ok(faces) = block_on(recognise(mesh, voxel, &mut Formula(distance)));
    faces
}

/// The solid of a model, or what is in its way.
pub(crate) fn built(distance: impl Fn(Vec3) -> f32 + Copy) -> Result<Solid, Vec<Problem>> {
    build(faces(distance))
}

/// Compares a solid with a model.
pub(crate) fn compared(
    solid: Solid,
    distance: impl Fn(Vec3) -> f32,
) -> Result<Checked, Vec<Problem>> {
    let Ok(checked) = block_on(check(solid, &cube(30.0), &mut Formula(distance)));
    checked
}

/// Everything that is no further than `reach` from the origin along any axis.
pub(crate) fn cube(reach: f32) -> Aabb {
    Aabb::new(Vec3::splat(-reach), Vec3::splat(reach))
}

pub(crate) fn box_of(p: Vec3, half: Vec3) -> f32 {
    let q = p.abs() - half;
    q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
}

/// How far `p` is from the y axis.
pub(crate) fn radius(p: Vec3) -> f32 {
    Vec2::new(p.x, p.z).length()
}

/// The larger one, but with a bevel of the width `by` where both are 0.
pub(crate) fn bevelled(a: f32, b: f32, by: f32) -> f32 {
    a.max(b).max((a + b + by) * FRAC_1_SQRT_2)
}

/// The smaller one, with a round fillet of the radius `r`.
pub(crate) fn filleted(a: f32, b: f32, r: f32) -> f32 {
    r.max(a.min(b)) - Vec2::new(r - a, r - b).max(Vec2::ZERO).length()
}

/// A block with a hole from top to bottom that has a bevel at its upper rim.
pub(crate) fn block(p: Vec3) -> f32 {
    block_with_hole(6.0, p)
}

pub(crate) fn block_with_hole(radius_of_hole: f32, p: Vec3) -> f32 {
    let hole = radius_of_hole - radius(p - Vec3::new(4.0, 0.0, -2.0));
    let block = box_of(p, Vec3::new(18.0, 8.0, 14.0));
    block.max(bevelled(hole, p.y - 8.0, 1.5).max(-8.0 - p.y))
}

/// A block without any holes.
pub(crate) fn plain_block(p: Vec3) -> f32 {
    box_of(p, Vec3::new(18.0, 8.0, 14.0))
}

/// A cone that stands on a flat side, with its tip at the height 12.
pub(crate) fn cone(p: Vec3) -> f32 {
    ((radius(p) + 0.5 * (p.y - 12.0)) * 0.894_427_2).max(-10.0 - p.y)
}

/// A post on a plate, with a fillet around its foot.
pub(crate) fn filleted_post(p: Vec3) -> f32 {
    let plate = box_of(p + 10.0 * Vec3::Y, Vec3::new(20.0, 4.0, 20.0));
    let post = (radius(p) - 7.0).max(p.y - 12.0);
    filleted(plate, post, 3.0).max(-14.0 - p.y)
}

/// A block with two bores through it that cross each other, with these radii.
pub(crate) fn crossing_bores(one: f32, other: f32, p: Vec3) -> f32 {
    let one = Vec2::new(p.y, p.z).length() - one;
    let other = Vec2::new(p.x, p.y).length() - other;
    box_of(p, Vec3::new(18.0, 12.0, 16.0)).max(-one.min(other))
}

/// A round post with a hole through it from the side.
pub(crate) fn post_with_hole(p: Vec3) -> f32 {
    let post = (radius(p) - 14.0).max(p.y.abs() - 16.0);
    post.max(5.0 - Vec2::new(p.y - 1.0, p.z - 2.0).length())
}

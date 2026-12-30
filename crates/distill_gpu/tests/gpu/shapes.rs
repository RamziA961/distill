//! Shapes for the tests, as meshes and as the distances that a field of them should hold.

use std::f32::consts::PI;

use distill_core::Triangle;
use glam::{Quat, Vec3};

/// A turn after which no face or edge of a box lies along the grid.
pub(crate) fn tilt() -> Quat {
    Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7)
}

/// A cube turned by `rotation`. Its faces are wound counterclockwise as seen from outside.
pub(crate) fn cube(center: Vec3, half: f32, rotation: Quat) -> Vec<Triangle> {
    let corner = |i: u32| {
        center
            + rotation
                * (half
                    * Vec3::new(
                        if i & 1 == 0 { -1.0 } else { 1.0 },
                        if i & 2 == 0 { -1.0 } else { 1.0 },
                        if i & 4 == 0 { -1.0 } else { 1.0 },
                    ))
    };
    let faces = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    faces
        .iter()
        .flat_map(|&[a, b, c, d]| {
            [
                Triangle::new(corner(a), corner(b), corner(c)),
                Triangle::new(corner(a), corner(c), corner(d)),
            ]
        })
        .collect()
}

/// A UV sphere with `segments` segments around it, and `rings` rings from pole to pole.
pub(crate) fn uv_sphere(radius: f32, segments: u32, rings: u32) -> Vec<Triangle> {
    open_uv_sphere(radius, segments, rings, 0)
}

/// The same as [`uv_sphere`], but without the first `open_rings` rings around +y, which leaves a
/// hole.
pub(crate) fn open_uv_sphere(
    radius: f32,
    segments: u32,
    rings: u32,
    open_rings: u32,
) -> Vec<Triangle> {
    let point = |ring: u32, segment: u32| {
        let (theta, phi) = (
            PI * ring as f32 / rings as f32,
            2.0 * PI * segment as f32 / segments as f32,
        );
        radius
            * Vec3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            )
    };
    let mut triangles = Vec::new();
    for ring in open_rings..rings {
        for segment in 0..segments {
            // The last segment ends exactly at the first one's points.
            let next = (segment + 1) % segments;
            let (a, b) = (point(ring, segment), point(ring, next));
            let (c, d) = (point(ring + 1, next), point(ring + 1, segment));
            if ring > 0 {
                triangles.push(Triangle::new(a, b, d));
            }
            if ring < rings - 1 {
                triangles.push(Triangle::new(b, c, d));
            }
        }
    }
    triangles
}

/// The distance to a box around the origin. `half` is half of its size.
pub(crate) fn cuboid(p: Vec3, half: Vec3) -> f32 {
    let q = p.abs() - half;
    q.max(Vec3::ZERO).length() + q.max_element().min(0.0)
}

/// `p` turned back by `angle` around `axis`, which is what `distill::space::rotate` returns.
pub(crate) fn turned_back(p: Vec3, axis: Vec3, angle: f32) -> Vec3 {
    Quat::from_axis_angle(axis, -angle) * p
}

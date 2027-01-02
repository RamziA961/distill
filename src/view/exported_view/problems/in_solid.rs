//! What is in the way of a solid.

use bevy::prelude::*;
use distill_core::TriangleMesh;
use distill_solid::Problem as InTheWay;

use super::{Kind, Problem, corners};
use crate::output::Examined;

/// How close the camera goes to a place without a face, as a multiple of its size.
const AWAY: f32 = 3.0;

/// How close the camera goes to what is only a point, in voxels.
const AWAY_FROM_POINT: f32 = 40.0;

/// Everything that is in the way of the solid of a model, by kind. Only the kinds that were found are
/// there, each with its largest first.
pub fn find(examined: &Examined) -> Vec<(Kind, Vec<Problem>)> {
    let mesh = &examined.mesh;
    let middles: Vec<Vec3> = mesh.iter_triangles().map(|t| t.centroid()).collect();
    let mut found: Vec<(Kind, Vec<Problem>)> = Vec::new();
    for problem in &examined.problems {
        // Without a model there is nothing to look at.
        let Some(point) = problem.point() else {
            continue;
        };
        let point = point.as_vec3();
        let problem_at = match problem {
            InTheWay::NotRecognised(place) => {
                let triangles = place.triangles.iter().map(|&at| mesh.triangle(at as usize));
                let size = place.bounds.extent().length();
                Problem {
                    corners: corners(triangles),
                    center: point,
                    outward: facing(mesh, &middles, place.triangles.iter().copied(), point),
                    size,
                    from: AWAY * size + AWAY_FROM_POINT * examined.voxel,
                }
            }
            _ => Problem {
                corners: Vec::new(),
                center: point,
                outward: facing(mesh, &middles, 0..middles.len() as u32, point),
                size: 0.0,
                from: AWAY_FROM_POINT * examined.voxel,
            },
        };
        let kind = Kind::InSolid(problem.kind());
        match found.iter_mut().find(|(other, _)| *other == kind) {
            Some((_, problems)) => problems.push(problem_at),
            None => found.push((kind, vec![problem_at])),
        }
    }
    for (_, problems) in &mut found {
        problems.sort_by(|a, b| b.size.total_cmp(&a.size));
    }
    found
}

/// The way that the mesh faces at the one of `triangles` that is closest to `point`. `middles` has the
/// middle of each triangle of `mesh`.
fn facing(
    mesh: &TriangleMesh,
    middles: &[Vec3],
    triangles: impl Iterator<Item = u32>,
    point: Vec3,
) -> Vec3 {
    let away = |triangle: &u32| middles[*triangle as usize].distance_squared(point);
    let nearest = triangles.min_by(|a, b| away(a).total_cmp(&away(b)));
    nearest.map_or(Vec3::ZERO, |triangle| {
        let normal = mesh.triangle(triangle as usize).area_normal();
        normal.normalize_or_zero()
    })
}

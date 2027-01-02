//! What is in the way of a solid.

use bevy::prelude::*;
use distill_core::{TriangleMesh, parallel};
use distill_solid::Problem as InTheWay;

use super::{Kind, Problem, corners};
use crate::output::Examined;

/// How close the camera goes to a place without a face, as a multiple of its size.
const AWAY: f32 = 3.0;

/// How close the camera goes to what is only a point, in voxels.
const AWAY_FROM_POINT: f32 = 40.0;

/// Everything that is in the way of the solid of a model, by kind. Only the kinds that were found are
/// there, each with its largest first. There can be thousands on a large mesh, so this pauses after
/// each.
pub async fn find(examined: &Examined) -> Vec<(Kind, Vec<Problem>)> {
    let mesh = &examined.mesh;
    let middles: Vec<Vec3> = mesh.iter_triangles().map(|t| t.centroid()).collect();
    let mut found: Vec<(Kind, Vec<Problem>)> = Vec::new();
    for problem in &examined.problems {
        parallel::pause().await;
        // Only an empty model has a problem that is nowhere, and there is no mesh of that.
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

#[cfg(test)]
mod tests {
    use bevy::{math::DVec3, tasks::block_on};
    use distill_solid::Kind as Cause;

    use super::*;

    /// What is found if `problems` are in the way of a model with two triangles. The one at the origin
    /// faces up, and the one 10 along x faces down.
    fn found(problems: Vec<InTheWay>) -> Vec<(Kind, Vec<Problem>)> {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let far = corners.map(|corner| corner + 10.0 * Vec3::X);
        block_on(find(&Examined {
            mesh: TriangleMesh {
                positions: [corners, far].concat(),
                triangles: vec![[0, 1, 2], [3, 5, 4]],
            },
            voxel: 0.5,
            faces: 0,
            outline: Vec::new(),
            problems,
        }))
    }

    #[test]
    fn a_point_is_seen_from_where_the_nearest_triangle_faces() {
        let at = DVec3::new(9.0, 0.0, 0.0);
        let problems = vec![
            InTheWay::Corner(DVec3::ZERO),
            InTheWay::Edge(at),
            InTheWay::Corner(at),
        ];
        let found = found(problems);
        let kinds: Vec<_> = found.iter().map(|(kind, all)| (*kind, all.len())).collect();
        let [corner, edge] = [Cause::Corner, Cause::Edge].map(Kind::InSolid);
        assert_eq!(kinds, [(corner, 2), (edge, 1)]);
        let [near, far] = &found[0].1[..] else {
            panic!("two corners");
        };
        assert_eq!((near.center, near.outward), (Vec3::ZERO, Vec3::Z));
        assert_eq!((far.center, far.outward), (at.as_vec3(), Vec3::NEG_Z));
        // There is nothing to colour, and the camera still keeps its distance.
        assert!(far.corners.is_empty());
        assert_eq!(far.from, 20.0);
    }
}

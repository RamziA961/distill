//! Flips the edges of a mesh so that they follow the sharp edges of the surface.
//!
//! A sharp edge can pass through the side of a cell without enclosing any of the cell's corners.
//! That cell then has no vertex, and the triangles around it cut straight across the edge, which
//! leaves a notch. The vertices on both sides of the notch are right, so it is enough to join them
//! the other way.

use std::collections::HashSet;

use distill_core::{Triangle, TriangleMesh};
use glam::Vec3;

/// The most times that all edges are looked at. Flipping one can make it worth flipping another.
const ROUNDS: usize = 8;

/// How much closer to the surface an edge has to get, in voxels. This leaves out flips that make
/// no difference.
const LEAST_GAIN: f32 = 0.01;

/// Answers questions about the surface.
pub(super) trait Surface {
    type Error;
    /// For each point, the way that the surface faces there, and how far off the point is in model
    /// units.
    async fn measure(&self, points: Vec<Vec3>) -> Result<Vec<(Vec3, f32)>, Self::Error>;
}

/// An edge that joins two triangles, `a b x` and `b a y`, and which triangles they are.
#[derive(Clone, Copy)]
struct Joint {
    a: u32,
    b: u32,
    x: u32,
    y: u32,
    triangles: [u32; 2],
}

impl Joint {
    /// The two triangles once the edge runs from `x` to `y` instead.
    fn flipped(self) -> [[u32; 3]; 2] {
        let Self { a, b, x, y, .. } = self;
        [[a, y, x], [y, b, x]]
    }
}

/// An edge between two vertices, whichever way it runs.
fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

/// A side of a triangle.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Side {
    /// The edge that it lies on: see [`key`].
    edge: (u32, u32),
    triangle: u32,
    /// Which of the triangle's corners it starts at.
    start: usize,
}

/// The middle of the edge between two vertices.
fn middle(mesh: &TriangleMesh, a: u32, b: u32) -> Vec3 {
    (mesh.positions[a as usize] + mesh.positions[b as usize]) / 2.0
}

fn triangle(mesh: &TriangleMesh, corners: [u32; 3]) -> Triangle {
    let [a, b, c] = corners.map(|corner| mesh.positions[corner as usize]);
    Triangle::new(a, b, c)
}

/// Flips each edge between two triangles of `mesh` if the other diagonal lies closer to the
/// surface. The mesh keeps its vertices, stays closed if it was, and gets no edges with more than
/// two triangles.
pub(super) async fn follow_edges<S: Surface>(
    mesh: &mut TriangleMesh,
    voxel: f32,
    surface: &S,
) -> Result<(), S::Error> {
    let mut sides = sides_of(mesh, 0..mesh.triangles.len() as u32);
    sides.sort_unstable();
    let mut joints = joints(mesh, sides.chunk_by(|one, other| one.edge == other.edge));
    for _ in 0..ROUNDS {
        let mut gains = gains(mesh, joints, LEAST_GAIN * voxel, surface).await?;
        gains.retain(|(_, joint)| can_flip(mesh, &sides, joint));
        let gains = facing_out(mesh, gains, surface).await?;
        let changed = flip(mesh, gains);
        if changed.is_empty() {
            break;
        }
        // Vertices never move, so now only the triangles that just changed matter.
        joints = joints_around(mesh, &mut sides, &changed);
    }
    Ok(())
}

/// The sides of `triangles`.
fn sides_of(mesh: &TriangleMesh, triangles: impl IntoIterator<Item = u32>) -> Vec<Side> {
    (triangles.into_iter())
        .flat_map(|triangle| {
            let corners = mesh.triangles[triangle as usize];
            (0..3).map(move |start| Side {
                edge: key(corners[start], corners[(start + 1) % 3]),
                triangle,
                start,
            })
        })
        .collect()
}

/// Brings `sides`, which holds all sides in order, up to date after the triangles in `changed` have
/// changed. Returns the joints that these are part of.
fn joints_around(mesh: &TriangleMesh, sides: &mut Vec<Side>, changed: &HashSet<u32>) -> Vec<Joint> {
    // Asking `changed` about millions of sides would be slow.
    let mut is_changed = vec![false; mesh.triangles.len()];
    for triangle in changed {
        is_changed[*triangle as usize] = true;
    }
    let new = sides_of(mesh, changed.iter().copied());
    sides.retain(|side| !is_changed[side.triangle as usize]);
    sides.extend(&new);
    // This sort is quick when most of the list is in order already.
    sides.sort();

    let mut edges: Vec<_> = new.iter().map(|side| side.edge).collect();
    edges.sort_unstable();
    edges.dedup();
    let on_edge = |edge| {
        let first = sides.partition_point(|side| side.edge < edge);
        let count = (sides[first..].iter()).take_while(|side| side.edge == edge);
        &sides[first..first + count.count()]
    };
    joints(mesh, edges.into_iter().map(on_edge))
}

/// The joints among some edges, each given as the sides that lie on it: those that join exactly two
/// triangles.
fn joints<'a>(mesh: &TriangleMesh, edges: impl Iterator<Item = &'a [Side]>) -> Vec<Joint> {
    // The corner that comes `after` the start of a side.
    let corner = |side: &Side, after: usize| {
        mesh.triangles[side.triangle as usize][(side.start + after) % 3]
    };
    edges
        .filter_map(|on_edge| {
            let [one, other] = on_edge else {
                return None;
            };
            let joint = Joint {
                a: corner(one, 0),
                b: corner(one, 1),
                x: corner(one, 2),
                y: corner(other, 2),
                triangles: [one.triangle, other.triangle],
            };
            // Two triangles that face the same way run along their edge in opposite directions.
            let agree = corner(other, 0) == joint.b && joint.x != joint.y;
            agree.then_some(joint)
        })
        .collect()
}

/// The joints that get closer to the surface by more than `least_gain` when they are flipped, and
/// by how much.
async fn gains<S: Surface>(
    mesh: &TriangleMesh,
    joints: Vec<Joint>,
    least_gain: f32,
    surface: &S,
) -> Result<Vec<(f32, Joint)>, S::Error> {
    let now = surface
        .measure(joints.iter().map(|j| middle(mesh, j.a, j.b)).collect())
        .await?;
    // Most edges are close enough already, so only look at the other diagonal of the rest.
    let (joints, now): (Vec<_>, Vec<_>) = (joints.into_iter().zip(now))
        .map(|(joint, (_, off))| (joint, off))
        .filter(|(_, off)| *off > least_gain)
        .unzip();
    let then = surface
        .measure(joints.iter().map(|j| middle(mesh, j.x, j.y)).collect())
        .await?;
    Ok((joints.into_iter().zip(now).zip(then))
        .map(|((joint, now), (_, then))| (now - then, joint))
        .filter(|(gain, _)| *gain > least_gain)
        .collect())
}

/// Whether the mesh allows this flip: it must not fold over itself, and must not get an edge that
/// it already has.
fn can_flip(mesh: &TriangleMesh, sides: &[Side], joint: &Joint) -> bool {
    let normal = |corners| triangle(mesh, corners).area_normal();
    let Joint { a, b, x, y, .. } = *joint;
    let before = normal([a, b, x]) + normal([b, a, y]);
    let folds = (joint.flipped().into_iter()).any(|corners| normal(corners).dot(before) <= 0.0);
    let exists = sides.binary_search_by_key(&key(x, y), |side| side.edge);
    !folds && exists.is_err()
}

/// Leaves out the flips that would make a triangle face into the solid.
async fn facing_out<S: Surface>(
    mesh: &TriangleMesh,
    gains: Vec<(f32, Joint)>,
    surface: &S,
) -> Result<Vec<(f32, Joint)>, S::Error> {
    let new: Vec<Triangle> = (gains.iter())
        .flat_map(|(_, joint)| joint.flipped())
        .map(|corners| triangle(mesh, corners))
        .collect();
    let measured = surface
        .measure(new.iter().map(Triangle::centroid).collect())
        .await?;
    let right: Vec<bool> = (new.iter().zip(measured))
        .map(|(new, (facing, _))| new.area_normal().dot(facing) >= 0.0)
        .collect();
    // Each joint has two new triangles.
    Ok((gains.into_iter().zip(right.as_chunks().0))
        .filter(|(_, [one, other])| *one && *other)
        .map(|(gain, _)| gain)
        .collect())
}

/// Flips the joints that gain most, at most one for each triangle. Returns the triangles that
/// changed.
fn flip(mesh: &mut TriangleMesh, mut gains: Vec<(f32, Joint)>) -> HashSet<u32> {
    gains.sort_by(|one, other| other.0.total_cmp(&one.0));
    let mut changed = HashSet::new();
    let mut added = HashSet::new();
    for (_, joint) in gains {
        let free = joint.triangles.iter().all(|t| !changed.contains(t));
        if free && added.insert(key(joint.x, joint.y)) {
            for (triangle, corners) in joint.triangles.into_iter().zip(joint.flipped()) {
                changed.insert(triangle);
                mesh.triangles[triangle as usize] = corners;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use futures_lite::future::block_on;

    use super::*;

    /// A roof whose ridge runs along x at y = 0, at a height of 0.
    struct Roof;

    impl Surface for Roof {
        type Error = ();
        async fn measure(&self, points: Vec<Vec3>) -> Result<Vec<(Vec3, f32)>, ()> {
            let measure = |p: &Vec3| {
                let facing = Vec3::new(0.0, p.y.signum(), 1.0);
                (facing, (p.z + p.y.abs()).abs())
            };
            Ok(points.iter().map(measure).collect())
        }
    }

    /// Two vertices on the ridge and one on each side, joined across the ridge.
    fn notched() -> TriangleMesh {
        TriangleMesh {
            positions: vec![
                Vec3::ZERO,
                Vec3::new(0.5, -1.0, -1.0),
                Vec3::X,
                Vec3::new(0.5, 1.0, -1.0),
            ],
            triangles: vec![[0, 1, 3], [1, 2, 3]],
        }
    }

    #[test]
    fn an_edge_across_a_ridge_is_flipped_onto_it() {
        let mut mesh = notched();
        block_on(follow_edges(&mut mesh, 1.0, &Roof)).unwrap();
        let on_ridge = |t: &[u32; 3]| t.contains(&0) && t.contains(&2);
        assert!(mesh.triangles.iter().all(on_ridge), "{:?}", mesh.triangles);
        for t in mesh.iter_triangles() {
            assert!(t.area_normal().z > 0.0, "it still faces up");
        }
        let flipped = mesh.clone();
        block_on(follow_edges(&mut mesh, 1.0, &Roof)).unwrap();
        assert_eq!(mesh, flipped, "there is nothing left to gain");
    }

    /// Another triangle has an edge along the ridge already, so one more would be shared by too
    /// many.
    #[test]
    fn no_edge_is_added_twice() {
        let mut mesh = notched();
        mesh.positions.push(Vec3::new(0.5, 0.0, -3.0));
        mesh.triangles.push([0, 2, 4]);
        let before = mesh.clone();
        block_on(follow_edges(&mut mesh, 1.0, &Roof)).unwrap();
        assert_eq!(mesh, before);
    }
}

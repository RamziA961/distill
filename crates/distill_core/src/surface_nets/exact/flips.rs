//! Flips the edges of a mesh so that they follow the sharp edges of the surface.
//!
//! A sharp edge can pass through the side of a cell without enclosing any of the cell's corners.
//! That cell then has no vertex, and the triangles around it cut straight across the edge, which
//! leaves a notch. The vertices on both sides of the notch are right, so it is enough to join them
//! the other way.

use std::collections::HashSet;

use glam::Vec3;

use super::{Distances, Probe, SLOPE_REACH};
use crate::{Triangle, TriangleMesh};

/// The most times that all edges are looked at. Flipping one can make it worth flipping another.
const ROUNDS: usize = 8;

/// How much closer to the surface an edge has to get, in voxels. This leaves out flips that make
/// no difference.
const LEAST_GAIN: f32 = 0.01;

/// The least that the distance is taken to change over its own length. Scripts can bend a field so
/// that it changes more slowly than a true distance, and a point is then further off than it says.
const LEAST_STEEPNESS: f32 = 0.2;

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
pub(super) async fn follow_edges<S: Distances>(
    mesh: &mut TriangleMesh,
    probe: &mut Probe<'_, S>,
) -> Result<(), S::Error> {
    let mut sides = sides_of(mesh, 0..mesh.triangles.len() as u32);
    sides.sort_unstable();
    let mut joints = joints(mesh, sides.chunk_by(|one, other| one.edge == other.edge));
    for _ in 0..ROUNDS {
        let mut gains = gains(mesh, joints, probe).await?;
        gains.retain(|(_, joint)| can_flip(mesh, &sides, joint));
        let gains = facing_out(mesh, gains, probe).await?;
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

/// The joints that get closer to the surface by more than [`LEAST_GAIN`] when they are flipped, and
/// by how much.
async fn gains<S: Distances>(
    mesh: &TriangleMesh,
    mut joints: Vec<Joint>,
    probe: &mut Probe<'_, S>,
) -> Result<Vec<(f32, Joint)>, S::Error> {
    let least = LEAST_GAIN * probe.voxel;
    let now = |joint: &Joint| middle(mesh, joint.a, joint.b);
    let then = |joint: &Joint| middle(mesh, joint.x, joint.y);

    // Measuring a slope takes many distances, and most edges lie on the surface already. So leave
    // out all those where the distances alone show that a flip cannot gain enough.
    let mut off = probe.distances(&each(&joints, now)).await?;
    keep_both(&mut joints, &mut off, |off| {
        off.abs() > LEAST_STEEPNESS * least
    });
    let flipped = probe.distances(&each(&joints, then)).await?;
    let mut closer: Vec<f32> = (off.iter().zip(flipped))
        .map(|(now, then)| now.abs() - then.abs())
        .collect();
    keep_both(&mut joints, &mut closer, |closer| {
        closer > LEAST_STEEPNESS * least
    });

    let slopes = probe.slopes(&each(&joints, now)).await?;
    Ok((joints.into_iter().zip(closer).zip(slopes))
        .map(|((joint, closer), slope)| (closer / slope.length().max(1e-6), joint))
        .filter(|(gain, _)| *gain > least)
        .collect())
}

/// The point that `place` gives for each of `joints`.
fn each(joints: &[Joint], place: impl Fn(&Joint) -> Vec3) -> Vec<Vec3> {
    joints.iter().map(place).collect()
}

/// Leaves out the joints whose number in `numbers` is not one to keep, and the number with it.
fn keep_both(joints: &mut Vec<Joint>, numbers: &mut Vec<f32>, is_kept: impl Fn(f32) -> bool) {
    let mut kept = numbers.iter().map(|number| is_kept(*number));
    joints.retain(|_| kept.next() == Some(true));
    numbers.retain(|number| is_kept(*number));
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
async fn facing_out<S: Distances>(
    mesh: &TriangleMesh,
    gains: Vec<(f32, Joint)>,
    probe: &mut Probe<'_, S>,
) -> Result<Vec<(f32, Joint)>, S::Error> {
    let reach = SLOPE_REACH * probe.voxel;
    let sides: Vec<Vec3> = (gains.iter())
        .flat_map(|(_, joint)| joint.flipped())
        .map(|corners| triangle(mesh, corners))
        .flat_map(|new| {
            let out = reach * new.area_normal().normalize_or_zero();
            [new.centroid() + out, new.centroid() - out]
        })
        .collect();
    let distances = probe.distances(&sides).await?;
    // Each joint has two new triangles, and each of those has two sides.
    Ok((gains.into_iter().zip(distances.as_chunks().0))
        .filter(|(_, [out, behind, other_out, other_behind])| {
            out >= behind && other_out >= other_behind
        })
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

    impl Distances for Roof {
        type Error = ();
        async fn at(&mut self, points: &[Vec3]) -> Result<Vec<f32>, ()> {
            Ok(points.iter().map(|p| p.z + p.y.abs()).collect())
        }
    }

    fn follow_roof(mesh: &mut TriangleMesh) {
        let mut probe = Probe {
            surface: &mut Roof,
            voxel: 1.0,
        };
        block_on(follow_edges(mesh, &mut probe)).unwrap();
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
        follow_roof(&mut mesh);
        let on_ridge = |t: &[u32; 3]| t.contains(&0) && t.contains(&2);
        assert!(mesh.triangles.iter().all(on_ridge), "{:?}", mesh.triangles);
        for t in mesh.iter_triangles() {
            assert!(t.area_normal().z > 0.0, "it still faces up");
        }
        let flipped = mesh.clone();
        follow_roof(&mut mesh);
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
        follow_roof(&mut mesh);
        assert_eq!(mesh, before);
    }
}

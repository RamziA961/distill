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
    fn measure(&self, points: Vec<Vec3>) -> Result<Vec<(Vec3, f32)>, Self::Error>;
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

/// Flips each edge between two triangles of `mesh` if the other diagonal lies closer to the
/// surface. The mesh keeps its vertices, stays closed if it was, and gets no edges with more than
/// two triangles.
pub(super) fn follow_edges<S: Surface>(
    mesh: &mut TriangleMesh,
    voxel: f32,
    surface: &S,
) -> Result<(), S::Error> {
    // Vertices never move, so after the first round only triangles that just changed matter.
    let mut changed = None;
    for _ in 0..ROUNDS {
        let flipped = flip_once(mesh, changed.as_ref(), LEAST_GAIN * voxel, surface)?;
        if flipped.is_empty() {
            break;
        }
        changed = Some(flipped);
    }
    Ok(())
}

/// Flips the edges that gain most, at most one for each triangle. It looks at the edges of the
/// triangles in `among`, or at all edges if that is `None`. Returns the triangles that changed.
fn flip_once<S: Surface>(
    mesh: &mut TriangleMesh,
    among: Option<&HashSet<u32>>,
    least_gain: f32,
    surface: &S,
) -> Result<HashSet<u32>, S::Error> {
    // Each edge, with a triangle that has it and where in that triangle it starts.
    let mut edges = Vec::with_capacity(mesh.triangles.len() * 3);
    for (triangle, corners) in mesh.triangles.iter().enumerate() {
        for start in 0..3 {
            let edge = key(corners[start], corners[(start + 1) % 3]);
            edges.push((edge, triangle as u32, start));
        }
    }
    edges.sort_unstable();

    let at = |vertex: u32| mesh.positions[vertex as usize];
    let middle = |a: u32, b: u32| (at(a) + at(b)) / 2.0;
    let joints: Vec<Joint> = edges
        .chunk_by(|one, other| one.0 == other.0)
        .filter_map(|uses| {
            let &[(_, one, i), (_, other, j)] = uses else {
                return None;
            };
            if among.is_some_and(|among| !among.contains(&one) && !among.contains(&other)) {
                return None;
            }
            let (first, second) = (
                &mesh.triangles[one as usize],
                &mesh.triangles[other as usize],
            );
            let joint = Joint {
                a: first[i],
                b: first[(i + 1) % 3],
                x: first[(i + 2) % 3],
                y: second[(j + 2) % 3],
                triangles: [one, other],
            };
            (second[j] == joint.b && joint.x != joint.y).then_some(joint)
        })
        .collect();

    let off = |points| -> Result<Vec<f32>, S::Error> {
        let measured = surface.measure(points)?;
        Ok(measured.into_iter().map(|(_, off)| off).collect())
    };
    // Most edges are close enough already, so only look at the other diagonal of the rest.
    let now = off(joints.iter().map(|j| middle(j.a, j.b)).collect())?;
    let (joints, now): (Vec<_>, Vec<_>) = (joints.into_iter().zip(now))
        .filter(|(_, off)| *off > least_gain)
        .unzip();
    let then = off(joints.iter().map(|j| middle(j.x, j.y)).collect())?;
    let triangle = |corners: [u32; 3]| {
        let [a, b, c] = corners.map(at);
        Triangle::new(a, b, c)
    };
    let normal = |corners| triangle(corners).area_normal();
    let gains: Vec<(f32, Joint)> = (joints.into_iter().zip(now).zip(then))
        .map(|((joint, now), then)| (now - then, joint))
        .filter(|(gain, joint)| {
            let Joint { a, b, x, y, .. } = *joint;
            let before = normal([a, b, x]) + normal([b, a, y]);
            let folds = joint
                .flipped()
                .map(normal)
                .iter()
                .any(|n| n.dot(before) <= 0.0);
            let exists = (edges.binary_search_by_key(&key(x, y), |edge| edge.0)).is_ok();
            *gain > least_gain && !folds && !exists
        })
        .collect();

    // A new triangle must not face into the solid.
    let new = gains.iter().flat_map(|(_, joint)| joint.flipped());
    let facing = surface.measure(new.map(|t| triangle(t).centroid()).collect())?;
    let mut gains: Vec<_> = (gains.into_iter().zip(facing.as_chunks::<2>().0))
        .filter(|((_, joint), facing)| {
            (joint.flipped().into_iter().zip(*facing))
                .all(|(corners, &(facing, _))| normal(corners).dot(facing) >= 0.0)
        })
        .map(|(gain, _)| gain)
        .collect();

    gains.sort_by(|one, other| other.0.total_cmp(&one.0));
    let (mut touched, mut added) = (HashSet::<u32>::new(), HashSet::new());
    for (_, joint) in gains {
        let free = joint.triangles.iter().all(|t| !touched.contains(t));
        if free && added.insert(key(joint.x, joint.y)) {
            for (triangle, corners) in joint.triangles.into_iter().zip(joint.flipped()) {
                touched.insert(triangle);
                mesh.triangles[triangle as usize] = corners;
            }
        }
    }
    Ok(touched)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A roof whose ridge runs along x at y = 0, at a height of 0.
    struct Roof;

    impl Surface for Roof {
        type Error = ();
        fn measure(&self, points: Vec<Vec3>) -> Result<Vec<(Vec3, f32)>, ()> {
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
        follow_edges(&mut mesh, 1.0, &Roof).unwrap();
        let on_ridge = |t: &[u32; 3]| t.contains(&0) && t.contains(&2);
        assert!(mesh.triangles.iter().all(on_ridge), "{:?}", mesh.triangles);
        for t in mesh.iter_triangles() {
            assert!(t.area_normal().z > 0.0, "it still faces up");
        }
        let flipped = mesh.clone();
        follow_edges(&mut mesh, 1.0, &Roof).unwrap();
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
        follow_edges(&mut mesh, 1.0, &Roof).unwrap();
        assert_eq!(mesh, before);
    }
}

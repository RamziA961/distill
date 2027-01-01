//! Looks for a surface of the model that a solid has no face for, such as a thin slit inside it. The
//! mesh can have missed that too, so this does not rely on it.
//!
//! The space is divided into large cubes. If the surface is further away than the corners of a cube,
//! there is none in it. The others are divided again, until they are as small as the smallest detail.
//! Nearly all that are left then are at a known face, and the rest are looked at closely. They have
//! to be that small: the distance only tells about the nearest surface, which can hide another one
//! behind it in the same cube.

use distill_core::{Aabb, Distances, Probe};
use futures_lite::future::yield_now;
use glam::{DVec3, IVec3, Vec3};

use super::{AT_ONCE, CLOSE, cells::Cells};
use crate::{
    problem::Problem,
    solid::{DETAIL, Solid},
};

/// How often the first cubes are divided into halves along each axis.
const HALVINGS: i32 = 6;

/// A point that cannot be moved closer to the surface than this, in voxels, is near none. A field
/// that is not a true distance can be small where there is no surface.
const FOUND: f32 = 1e-3;

/// The places that are reported are at least this far from each other, in voxels.
const SPACED: f64 = 10.0;

/// What the model has within `bounds` and `solid` does not: a point on each surface without a face,
/// and places where the model gives no distance. `pieces` are the edges of each face.
pub(super) async fn surfaces<S: Distances>(
    solid: &Solid,
    pieces: &[Vec<[DVec3; 2]>],
    bounds: &Aabb,
    surface: &mut S,
) -> Result<Vec<Problem>, S::Error> {
    let known = Known::new(solid, pieces);
    let mut missing = Spaced::default();
    let mut unclear = Spaced::default();
    let apart = SPACED * solid.net.voxel;
    let large = (DETAIL * solid.net.voxel) as f32 * 2.0_f32.powi(HALVINGS);
    let count = (bounds.extent() / large).ceil().max(Vec3::ONE).as_ivec3();
    let mut cubes: Vec<Vec3> = Vec::new();
    for x in 0..count.x {
        for y in 0..count.y {
            cubes.extend((0..count.z).map(|z| {
                let place = IVec3::new(x, y, z).as_vec3() + 0.5;
                bounds.min + large * place
            }));
        }
    }
    let mut size = large;
    for left in (0..=HALVINGS).rev() {
        let mut next = Vec::new();
        for some in cubes.chunks(AT_ONCE) {
            yield_now().await;
            let distances = surface.at(some).await?;
            let corner = 0.5 * size * 3.0_f32.sqrt();
            let near: Vec<(Vec3, f32)> = (some.iter().copied().zip(distances))
                .filter(|(at, distance)| {
                    if distance.is_nan() {
                        unclear.add(at.as_dvec3(), apart);
                    }
                    distance.abs() <= corner
                })
                .collect();
            if left > 0 {
                let corners =
                    (0..8).map(|i| Vec3::new((i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2) as f32));
                let smaller: Vec<Vec3> = corners.map(|at| 0.5 * size * (at - 0.5)).collect();
                next.extend(
                    near.iter()
                        .flat_map(|(at, _)| smaller.iter().map(move |by| *at + *by)),
                );
            } else {
                let unknown = near
                    .into_iter()
                    .filter(|(at, distance)| !known.explains(at.as_dvec3(), f64::from(*distance)));
                let unknown = unknown.map(|(at, _)| at).collect();
                for place in on_no_face(&known, unknown, surface).await? {
                    missing.add(place, apart);
                }
            }
        }
        cubes = next;
        size *= 0.5;
    }
    let missing = missing.0.into_iter().map(Problem::Missing);
    let unclear = unclear.0.into_iter().map(Problem::Unclear);
    Ok(missing.chain(unclear).collect())
}

/// Places that are not close to each other, as one is enough to find the others.
#[derive(Default)]
struct Spaced(Vec<DVec3>);

impl Spaced {
    fn add(&mut self, place: DVec3, apart: f64) {
        if self.0.iter().all(|other| other.distance(place) > apart) {
            self.0.push(place);
        }
    }
}

/// Moves `points` onto the surface, and gives those that are then on no face.
async fn on_no_face<S: Distances>(
    known: &Known<'_>,
    points: Vec<Vec3>,
    surface: &mut S,
) -> Result<Vec<DVec3>, S::Error> {
    let voxel = known.solid.net.voxel;
    let mut probe = Probe::new(surface, voxel as f32);
    let settled = probe.onto_surface(points).await?;
    let distances = probe.distances(&settled).await?;
    let found = FOUND * voxel as f32;
    Ok((settled.iter().zip(distances))
        .filter(|(at, distance)| distance.abs() < found && !known.explains(at.as_dvec3(), 0.0))
        .map(|(at, _)| at.as_dvec3())
        .collect())
}

/// Finds the faces near a point.
struct Known<'a> {
    solid: &'a Solid,
    /// The faces that have an edge there, or a triangle with a corner there.
    faces: Cells<usize>,
}

impl<'a> Known<'a> {
    fn new(solid: &'a Solid, pieces: &[Vec<[DVec3; 2]>]) -> Self {
        let mut faces = Cells::new(solid.net.voxel);
        for (corners, face) in solid.net.mesh.triangles.iter().zip(&solid.of_triangles) {
            for corner in corners {
                faces.add(solid.net.place(*corner), *face);
            }
        }
        // A thin tip of a face can reach further than its triangles do.
        for (face, pieces) in pieces.iter().enumerate() {
            for [from, _] in pieces {
                faces.add(*from, face);
            }
        }
        Self { solid, faces }
    }

    /// Whether a face is just as far from `point` as the model is, so that there is nothing else.
    fn explains(&self, point: DVec3, distance: f64) -> bool {
        self.faces.near(point).any(|face| {
            let face = &self.solid.faces[face];
            let off = face.surface.distance(point);
            let off = if face.faces_out { off } else { -off };
            (off - distance).abs() < CLOSE * self.solid.net.voxel
        })
    }
}

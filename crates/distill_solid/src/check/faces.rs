//! Asks whether the model ends at every face and every edge of a solid. The points are much closer
//! together than the voxels that the faces were recognised on.

use distill_core::{Distances, Probe, TriangleMesh, parallel};
use futures_lite::future::yield_now;
use glam::{DVec3, Vec3};

use super::{AT_ONCE, CLOSE};
use crate::{
    path::distance_to_piece,
    problem::Problem,
    solid::{DETAIL, Solid},
};

/// A field that changes more slowly than this, compared with a true distance, is taken to change
/// this fast.
const LEAST_STEEPNESS: f64 = 0.05;

/// A point that is moved onto a face can end up just past its edge, where the model is not. This is
/// how far, in voxels. The edges are asked about on their own.
const PAST_EDGE: f64 = 0.05;

/// How many points are looked at in one go. For each, the distance is asked for three times.
const POINTS_AT_ONCE: usize = AT_ONCE / 3;

/// A point on a face, which the model should go through.
#[derive(Clone, Copy)]
struct Point {
    face: usize,
    at: DVec3,
    /// The triangle that it came from, if it is not on an edge.
    triangle: Option<usize>,
}

/// How far the model is from a point on a face.
#[derive(Clone, Copy)]
struct Off {
    by: f64,
    at: DVec3,
}

/// The worst place on each face that the model does not go through. `pieces` are the edges of each
/// face.
pub(super) async fn wrong<S: Distances>(
    solid: &Solid,
    pieces: &[Vec<[DVec3; 2]>],
    surface: &mut S,
) -> Result<Vec<Problem>, S::Error> {
    let mut asked = Asked {
        solid,
        pieces,
        around: faces_around(solid),
        worst: vec![None; solid.faces.len()],
    };
    for (face, pieces) in pieces.iter().enumerate() {
        for some in pieces.as_flattened().chunks(POINTS_AT_ONCE) {
            let on_edge = |at: &DVec3| Point {
                face,
                at: *at,
                triangle: None,
            };
            let points: Vec<Point> = some.iter().map(on_edge).collect();
            asked.ask(&points, surface).await?;
        }
    }
    let mut next = 0;
    while next < solid.net.len() {
        let points = asked.points_from(&mut next);
        asked.ask(&points, surface).await?;
    }
    let wrong: Vec<DVec3> = (asked.worst.iter().flatten()).map(|off| off.at).collect();
    problems(&wrong, solid.net.voxel, surface).await
}

/// What the model said so far.
struct Asked<'a> {
    solid: &'a Solid,
    /// The edges of each face.
    pieces: &'a [Vec<[DVec3; 2]>],
    /// The faces around each vertex of the mesh.
    around: Vec<Vec<usize>>,
    /// The worst place on each face that is wrong.
    worst: Vec<Option<Off>>,
}

impl Asked<'_> {
    /// Points all over the triangles from `next` on, as many as are looked at in one go. Moves
    /// `next` past these triangles.
    fn points_from(&self, next: &mut usize) -> Vec<Point> {
        let Solid {
            net, of_triangles, ..
        } = self.solid;
        let apart = DETAIL * net.voxel;
        let first = *next;
        let mut count = 0;
        while *next < net.len() && count < POINTS_AT_ONCE {
            count += parts(&net.mesh, *next, apart).pow(2) as usize;
            *next += 1;
        }
        let points = parallel::each((*next - first) as u32, |i| {
            let triangle = first + i as usize;
            (spread(&net.mesh, triangle, apart).into_iter())
                .map(|at| Point {
                    face: of_triangles[triangle],
                    at,
                    triangle: Some(triangle),
                })
                .collect::<Vec<_>>()
        });
        points.into_iter().flatten().collect()
    }

    /// Asks how far the model is from each of `points`, and keeps the worst.
    async fn ask<S: Distances>(
        &mut self,
        points: &[Point],
        surface: &mut S,
    ) -> Result<(), S::Error> {
        yield_now().await;
        let close = CLOSE * self.solid.net.voxel;
        let mut offs = offs(self.solid, points, surface).await?;
        let doubted: Vec<(usize, Point)> = (points.iter().enumerate())
            .filter(|(i, _)| offs[*i].by > close)
            .flat_map(|(i, point)| self.on_others(*point).map(move |other| (i, other)))
            .collect();
        let others: Vec<Point> = doubted.iter().map(|(_, point)| *point).collect();
        for ((i, _), other) in doubted
            .iter()
            .zip(self::offs(self.solid, &others, surface).await?)
        {
            if other.by < offs[*i].by {
                offs[*i] = other;
            }
        }
        for (point, off) in points.iter().zip(offs) {
            let worst = &self.worst[point.face];
            let is_worse = off.by > worst.map_or(close, |worst| worst.by);
            if is_worse && !self.is_past_edge(*point, off.at) {
                self.worst[point.face] = Some(off);
            }
        }
        Ok(())
    }

    /// The same point for each of the faces around its triangle. The mesh is a little ragged at the
    /// edges, so a point there can lie on a face nearby.
    fn on_others(&self, point: Point) -> impl Iterator<Item = Point> {
        let corners = (point.triangle).map(|triangle| self.solid.net.mesh.triangles[triangle]);
        (corners.into_iter().flatten())
            .flat_map(|corner| &self.around[corner as usize])
            .map(move |face| Point {
                face: *face,
                ..point
            })
    }

    /// Whether `point` ended up past an edge of its face when it was moved to `at`.
    fn is_past_edge(&self, point: Point, at: DVec3) -> bool {
        let past = PAST_EDGE * self.solid.net.voxel;
        let is_near = |piece: &[DVec3; 2]| distance_to_piece(*piece, at) < past;
        point.triangle.is_some() && self.pieces[point.face].iter().any(is_near)
    }
}

/// What is wrong at each of `places`, with how far the model really is from there.
async fn problems<S: Distances>(
    places: &[DVec3],
    voxel: f64,
    surface: &mut S,
) -> Result<Vec<Problem>, S::Error> {
    let at: Vec<Vec3> = places.iter().map(|place| place.as_vec3()).collect();
    let mut probe = Probe::new(surface, voxel as f32);
    let distances = probe.distances(&at).await?;
    let slopes = probe.slopes(&at).await?;
    Ok((places.iter().zip(distances).zip(slopes))
        .map(|((point, distance), slope)| {
            let steepness = f64::from(slope.length()).max(LEAST_STEEPNESS);
            Problem::Off {
                point: *point,
                by: f64::from(distance.abs()) / steepness,
            }
        })
        .collect())
}

/// How many parts the sides of a triangle are divided into, so that none is longer than `apart`.
fn parts(mesh: &TriangleMesh, triangle: usize, apart: f64) -> u32 {
    let triangle = mesh.triangle(triangle);
    let [a, b, c] = [triangle.a, triangle.b, triangle.c].map(Vec3::as_dvec3);
    let longest = a.distance(b).max(b.distance(c)).max(c.distance(a));
    (longest / apart).ceil().max(1.0) as u32
}

/// Points all over a triangle, which are no further than `apart` from each other.
fn spread(mesh: &TriangleMesh, triangle: usize, apart: f64) -> Vec<DVec3> {
    let parts = parts(mesh, triangle, apart);
    let triangle = mesh.triangle(triangle);
    let [a, b, c] = [triangle.a, triangle.b, triangle.c].map(Vec3::as_dvec3);
    let place = |i: f64, j: f64| a + (i * (b - a) + j * (c - a)) / f64::from(parts);
    // The triangle is divided into smaller ones, and these are their middles.
    (0..parts)
        .flat_map(|i| (0..parts - i).map(move |j| (f64::from(i), f64::from(j), i + j + 1 < parts)))
        .flat_map(|(i, j, has_other)| {
            let other = has_other.then(|| place(i + 2.0 / 3.0, j + 2.0 / 3.0));
            [place(i + 1.0 / 3.0, j + 1.0 / 3.0)]
                .into_iter()
                .chain(other)
        })
        .collect()
}

/// The faces around each vertex of the mesh.
fn faces_around(solid: &Solid) -> Vec<Vec<usize>> {
    let mut around: Vec<Vec<usize>> = vec![Vec::new(); solid.net.mesh.positions.len()];
    for (corners, face) in solid.net.mesh.triangles.iter().zip(&solid.of_triangles) {
        for corner in corners {
            if !around[*corner as usize].contains(face) {
                around[*corner as usize].push(*face);
            }
        }
    }
    around
}

/// Moves each point onto its face, and says about how far the model is from there, and where that
/// is. It is infinitely far if the model is on the wrong side, or if there is no answer.
async fn offs<S: Distances>(
    solid: &Solid,
    points: &[Point],
    surface: &mut S,
) -> Result<Vec<Off>, S::Error> {
    let asked: Vec<(Vec3, Vec3)> = parallel::each(points.len() as u32, |i| {
        let point = points[i as usize];
        let face = &solid.faces[point.face];
        let nearest = face.surface.nearest(point.at);
        let normal = face.surface.normal(nearest);
        let out = if face.faces_out { normal } else { -normal };
        (nearest.as_vec3(), out.as_vec3())
    });
    let changes = (Probe::new(surface, solid.net.voxel as f32).across(&asked)).await?;
    Ok((points.iter().zip(&asked).zip(changes))
        .map(|((point, (at, _)), change)| {
            // Beside an edge, the field can be level on one side. It is not on both.
            let steepest = change.before.abs().max(change.after.abs());
            let steepness = f64::from(steepest).max(LEAST_STEEPNESS);
            // At an edge, a step away from one face can lead along another. Only points on the face
            // itself say which side the model is on.
            let is_on_edge = point.triangle.is_none();
            let is_right =
                change.here.is_finite() && (is_on_edge || change.before + change.after > 0.0);
            let by = if is_right {
                f64::from(change.here.abs()) / steepness
            } else {
                f64::INFINITY
            };
            Off {
                by,
                at: at.as_dvec3(),
            }
        })
        .collect())
}

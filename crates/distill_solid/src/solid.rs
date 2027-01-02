//! What a solid is: faces that end at edges, which end at corners.

use std::f64::consts::{PI, TAU};

use glam::DVec3;

use crate::{
    face_map::FaceMap,
    net::Net,
    path::{distance_to_piece, lengths},
    spline::Spline,
    surface::Surface,
};

/// The smallest detail that a solid can have, in voxels. The [check](crate::check) looks at points
/// that are this far apart, so it could not say whether anything smaller is right.
pub(crate) const DETAIL: f64 = 0.25;

/// How many straight lines stand for an edge, where it does not have to be exact.
pub(crate) const PIECES: u32 = 64;

/// A model made of faces that fit together without gaps. [`build`](crate::build) makes it.
#[derive(Debug)]
pub struct Solid {
    /// The mesh that this was built from.
    pub(crate) net: Net,
    /// The face of each of its triangles.
    pub(crate) of_triangles: Vec<usize>,
    /// The furthest that an edge or a corner is from its faces.
    pub(crate) gap: f64,
    pub(crate) corners: Vec<DVec3>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) faces: Vec<SolidFace>,
    pub(crate) bodies: Vec<Body>,
}

/// A part of a [`Solid`] that touches no other. Its faces are given by their index in
/// [`Solid::faces`].
#[derive(Clone, Debug)]
pub(crate) struct Body {
    /// The faces around it.
    pub outside: Vec<usize>,
    /// The faces around each void inside it.
    pub voids: Vec<Vec<usize>>,
}

/// An edge between two faces of a [`Solid`].
#[derive(Clone, Debug)]
pub(crate) struct Edge {
    /// The corners where it starts and ends. Both are the same if it goes all the way around.
    pub corners: [usize; 2],
    pub curve: Curve,
}

/// A face of a [`Solid`].
#[derive(Clone, Debug)]
pub(crate) struct SolidFace {
    pub surface: Surface,
    /// Whether the surface's [`normal`](Surface::normal) points out of the solid.
    pub faces_out: bool,
    /// The way around each of its borders, with the face on the left as seen from outside.
    pub borders: Vec<Border>,
}

/// A closed way around a face.
pub(crate) type Border = Vec<Stretch>;

/// A part of a [`Border`], which goes along one edge.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stretch {
    pub edge: usize,
    /// Whether it goes from the start of the edge to its end.
    pub forwards: bool,
}

impl Stretch {
    /// The corners where it starts and ends. `edges` are all those of the solid.
    pub fn ends(&self, edges: &[Edge]) -> [usize; 2] {
        let [start, end] = edges[self.edge].corners;
        if self.forwards {
            [start, end]
        } else {
            [end, start]
        }
    }
}

/// The shape of an [`Edge`].
#[derive(Clone, Debug)]
pub(crate) enum Curve {
    Line { from: DVec3, to: DVec3 },
    Circle(Circle),
    Spline(Spline),
}

/// A circle, or a part of one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Circle {
    pub center: DVec3,
    /// The direction that it runs around, anticlockwise as seen against it. Its length is 1.
    pub axis: DVec3,
    /// The direction from the center to the start. Its length is 1.
    pub out: DVec3,
    pub radius: f64,
    /// How far it goes around, in radians.
    pub angle: f64,
}

impl Solid {
    /// Where the faces are, and lines along the calculated edges. There can be more faces than were
    /// [found](crate::Faces::list), because a whole ball is cut in two, for example.
    pub fn face_map(&self) -> FaceMap {
        let edges = (self.edges.iter()).flat_map(|edge| match &edge.curve {
            // Lines that are shorter than a pixel have gaps between them on the screen, so a straight
            // edge is a single line.
            Curve::Line { from, to } => vec![[*from, *to]],
            curve => curve.short_pieces(self.net.voxel),
        });
        FaceMap::new(
            &self.net,
            self.faces.iter().map(|face| (face.surface, face.faces_out)),
            self.of_triangles
                .iter()
                .map(|face| Some(*face as u32))
                .collect(),
            edges.collect(),
        )
    }

    /// How close two points have to be to count as one.
    pub(crate) fn exact(&self) -> f64 {
        /// The least that this is, in voxels. Rounding is always smaller.
        const LEAST: f64 = 1e-4;
        self.gap.max(LEAST * self.net.voxel)
    }

    /// A place where the faces do not close, if there is one. Each edge has a face on both sides,
    /// which go along it in opposite directions, and each border goes on where the last edge ended.
    pub(crate) fn hole(&self) -> Option<DVec3> {
        let mut sides = vec![[0, 0]; self.edges.len()];
        for border in self.faces.iter().flat_map(|face| &face.borders) {
            for (stretch, next) in border.iter().zip(border.iter().cycle().skip(1)) {
                sides[stretch.edge][usize::from(stretch.forwards)] += 1;
                let end = stretch.ends(&self.edges)[1];
                if end != next.ends(&self.edges)[0] {
                    return Some(self.corners[end]);
                }
            }
        }
        let open = sides.iter().position(|sides| *sides != [1, 1])?;
        Some(self.edges[open].curve.at(0.5))
    }

    /// Straight lines that stand for a border, in its order.
    fn pieces(&self, border: &[Stretch]) -> impl Iterator<Item = [DVec3; 2]> {
        border.iter().flat_map(|stretch| {
            let pieces = self.edges[stretch.edge].curve.pieces(PIECES);
            let count = pieces.len();
            (0..count).map(move |i| {
                if stretch.forwards {
                    pieces[i]
                } else {
                    let [from, to] = pieces[count - 1 - i];
                    [to, from]
                }
            })
        })
    }

    /// Which border of a flat face goes around the outside of it. The others go around holes. On
    /// other surfaces there may be no such border, as on a cylinder, which has one at each end.
    pub(crate) fn outer_border(&self, face: usize) -> Option<usize> {
        let face = &self.faces[face];
        let Surface::Plane(plane) = face.surface else {
            return None;
        };
        let areas: Vec<f64> = (face.borders.iter())
            .map(|border| {
                let twice: DVec3 = self.pieces(border).map(|[from, to]| from.cross(to)).sum();
                twice.dot(plane.normal).abs()
            })
            .collect();
        (0..areas.len()).max_by(|a, b| areas[*a].total_cmp(&areas[*b]))
    }

    /// The tip of a cone, if it is on this face and not at a border. The borders then go once around
    /// the axis. Otherwise, each way around is undone by another.
    pub(crate) fn tip(&self, face: usize) -> Option<DVec3> {
        let face = &self.faces[face];
        let Surface::Cone(cone) = face.surface else {
            return None;
        };
        let (axis, tip) = (cone.axis.direction, cone.tip());
        let pieces = || face.borders.iter().flat_map(|border| self.pieces(border));
        if pieces().any(|piece| distance_to_piece(piece, tip) < self.exact()) {
            return None;
        }
        let around: f64 = pieces()
            .map(|piece| piece.map(|at| (at - tip).reject_from_normalized(axis)))
            .map(|[a, b]| a.cross(b).dot(axis).atan2(a.dot(b)))
            .sum();
        (around.abs() > PI).then_some(tip)
    }
}

impl Curve {
    /// Points along the curve, from its start to its end. There are as many `pieces` between them.
    pub fn points(&self, pieces: u32) -> Vec<DVec3> {
        (0..=pieces)
            .map(|i| self.at(f64::from(i) / f64::from(pieces)))
            .collect()
    }

    /// The same as straight lines from one point to the next.
    pub fn pieces(&self, pieces: u32) -> Vec<[DVec3; 2]> {
        self.points(pieces).array_windows().copied().collect()
    }

    /// The same, with as many pieces as it takes for none to be longer than about `longest`.
    pub fn short_pieces(&self, longest: f64) -> Vec<[DVec3; 2]> {
        self.pieces((self.length() / longest).ceil().max(1.0) as u32)
    }

    /// About how long the curve is.
    pub fn length(&self) -> f64 {
        lengths(&self.points(PIECES))[PIECES as usize]
    }

    /// The point at the part `t` of the curve, from 0 at its start to 1 at its end.
    pub fn at(&self, t: f64) -> DVec3 {
        match self {
            Self::Line { from, to } => from.lerp(*to, t),
            Self::Circle(circle) => circle.at(t * circle.angle),
            Self::Spline(spline) => spline.at(t),
        }
    }

    /// The nearest point of the whole line or circle that this is a part of, and the direction in
    /// which it runs there.
    pub(crate) fn nearest(&self, point: DVec3) -> Option<(DVec3, DVec3)> {
        match self {
            Self::Line { from, to } => {
                let along = (*to - *from).try_normalize()?;
                Some((
                    *from + (point - *from).project_onto_normalized(along),
                    along,
                ))
            }
            Self::Circle(circle) => {
                let from = point - circle.center;
                let out = from.reject_from_normalized(circle.axis).try_normalize()?;
                Some((circle.center + circle.radius * out, circle.axis.cross(out)))
            }
            Self::Spline(_) => None,
        }
    }

    /// The part of the whole line or circle that runs from `start` to `end`.
    pub(crate) fn between(&self, start: DVec3, end: DVec3) -> Option<Self> {
        match self {
            Self::Line { .. } => Some(Self::Line {
                from: start,
                to: end,
            }),
            Self::Circle(circle) => circle.between(start, end).map(Self::Circle),
            Self::Spline(_) => None,
        }
    }
}

impl Circle {
    /// The part of the whole circle that runs from `start` to `end`. If those are the same, it is
    /// all of it.
    pub(crate) fn between(&self, start: DVec3, end: DVec3) -> Option<Self> {
        let out = (start - self.center)
            .reject_from_normalized(self.axis)
            .try_normalize()?;
        let to_end = end - self.center;
        let angle = if start.distance(end) < 1e-9 * self.radius {
            TAU
        } else {
            (to_end.dot(self.axis.cross(out)))
                .atan2(to_end.dot(out))
                .rem_euclid(TAU)
        };
        Some(Self {
            out,
            angle,
            ..*self
        })
    }

    /// The point that is `angle` further than the start, in radians.
    fn at(&self, angle: f64) -> DVec3 {
        let (sin, cos) = (angle % TAU).sin_cos();
        self.center + self.radius * (cos * self.out + sin * self.axis.cross(self.out))
    }
}

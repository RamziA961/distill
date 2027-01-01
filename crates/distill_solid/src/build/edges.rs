//! Finds the edges of a solid.

use super::{Builder, MOST_MOVED, contact::Contact, corners::Corners, curve::Course};
use crate::{
    path::Path,
    problem::Problem,
    solid::{Curve, DETAIL, Edge, PIECES},
};

/// How closely a curve follows its edge, as a part of how far it can be from it. Two edges can leave
/// a corner at a very small angle, and must not cross there.
const FITTED: f64 = 0.02;

/// The edges of a solid.
pub(super) struct Edges {
    pub list: Vec<Edge>,
    /// The edge that each chain became. A chain that lies within one corner is none.
    pub of_chains: Vec<Option<usize>>,
    /// The furthest that any of them is from its faces.
    pub gap: f64,
}

impl Builder<'_> {
    /// The edge along each chain. One that goes around without a corner gets one where it starts.
    pub(super) fn edges(&self, corners: &mut Corners) -> Result<Edges, Vec<Problem>> {
        let mut edges = Edges {
            list: Vec::new(),
            of_chains: Vec::new(),
            gap: 0.0,
        };
        let mut problems = Vec::new();
        for contact in &self.contacts {
            let mut number = None;
            if !self.is_within_corner(contact, corners) {
                match self.edge(contact, corners) {
                    Ok((edge, off)) => {
                        number = Some(edges.list.len());
                        edges.list.push(edge);
                        edges.gap = edges.gap.max(off);
                    }
                    Err(problem) => problems.push(problem),
                }
            }
            edges.of_chains.push(number);
        }
        if problems.is_empty() {
            // A border that became nothing was much smaller than a voxel.
            let borders = self.outline.parts.iter().flat_map(|part| &part.borders);
            problems.extend(
                borders
                    .filter(|border| (border.iter()).all(|at| edges.of_chains[at.edge].is_none()))
                    .map(|border| Problem::Edge(self.contacts[border[0].edge].path.at(0.0))),
            );
        }
        if problems.is_empty() {
            Ok(edges)
        } else {
            Err(problems)
        }
    }

    /// The edge along a chain, and the furthest that it is from its faces.
    fn edge(&self, contact: &Contact, corners: &mut Corners) -> Result<(Edge, f64), Problem> {
        let mut points = contact.path.points().to_vec();
        let last = points.len() - 1;
        let ends = match contact.ends.map(|vertex| corners.at.get(&vertex)) {
            [Some(start), Some(end)] => [*start, *end],
            _ => {
                corners.points.push(contact.meeting.near(points[0]));
                [corners.points.len() - 1; 2]
            }
        };
        let [start, end] = ends.map(|corner| corners.points[corner]);
        (points[0], points[last]) = (start, end);
        let path = Path::through(points);
        let curve = match &contact.seam {
            Some(seam) => seam.between(start, end),
            None => curve(contact, &path),
        };
        let problem = || Problem::Edge(path.at(0.5));
        let curve = curve.ok_or_else(problem)?;
        let points = curve.points(PIECES);
        let off = (points.iter())
            .map(|at| contact.meeting.off(*at))
            .fold(0.0, f64::max);
        // It also has to be the right part of the curve, such as the near side of a circle.
        let is_there = (points.iter()).all(|at| path.distance(*at) < MOST_MOVED * self.voxel());
        if !is_there || off > contact.allowed || curve.length() < DETAIL * self.voxel() {
            return Err(problem());
        }
        let corners = ends;
        Ok((Edge { corners, curve }, off))
    }
}

/// The curve along which the surfaces of a contact meet near `path`, which goes from corner to
/// corner.
fn curve(contact: &Contact, path: &Path) -> Option<Curve> {
    let course = Course {
        roughly: |t| path.at(t),
        onto: |point| contact.meeting.near(point),
        off: |point| contact.meeting.near(point).distance(point),
    };
    course.curve(FITTED * contact.exact).or_else(|| {
        // Surfaces that hardly touch can also cut through each other at a very small angle. Then it
        // is unclear where exactly, so the curve only has to be close to both.
        let cutting = contact.meeting.cutting();
        let course = Course {
            roughly: |t| path.at(t),
            onto: |point| cutting.near(point),
            off: |point| cutting.off(point),
        };
        course.curve(contact.allowed)
    })
}

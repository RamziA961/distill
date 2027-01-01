//! Finds the curve of an edge: a line, a circle, or a spline where it is neither.

use std::f64::consts::TAU;

use glam::{DVec2, DVec3};

use crate::{
    fit::{circle, directions},
    solid::{Circle, Curve},
    spline::Spline,
};

/// How many points a curve is tried on at first.
const POINTS: usize = 17;

/// The most points that a spline goes through.
const MOST_POINTS: usize = 513;

/// The line or circle that goes through all of `points`, no further than `within` from each.
pub(super) fn simple(points: &[DVec3], within: f64) -> Option<Curve> {
    (line(points).into_iter())
        .chain(circle_through(points))
        .find(|curve| {
            let off = |point: &DVec3| curve.nearest(*point).map(|(at, _)| at.distance(*point));
            points.iter().filter_map(off).all(|off| off < within)
        })
}

/// An edge whose curve is not known yet.
pub(super) struct Course<G, O, F> {
    /// Roughly where the edge is at each part of it, from 0 to 1. At 0 and 1 this is exact.
    pub roughly: G,
    /// Moves a point that is near the edge onto it.
    pub onto: O,
    /// How far a point is from where it may be.
    pub off: F,
}

impl<G: Fn(f64) -> DVec3, O: Fn(DVec3) -> DVec3, F: Fn(DVec3) -> f64> Course<G, O, F> {
    /// The simplest curve that runs no further than `within` from the edge.
    pub fn curve(&self, within: f64) -> Option<Curve> {
        let points: Vec<DVec3> = (0..POINTS)
            .map(|i| match i as f64 / (POINTS - 1) as f64 {
                t if t == 0.0 || t == 1.0 => (self.roughly)(t),
                t => (self.onto)((self.roughly)(t)),
            })
            .collect();
        (line(&points).into_iter())
            .chain(circle_through(&points))
            .find(|curve| {
                let ends = [(0.0, points[0]), (1.0, points[POINTS - 1])];
                let meets_ends = (ends.iter()).all(|(t, end)| curve.at(*t).distance(*end) < within);
                // It may wave between the points that it was made from, so it is tried on others.
                let mut others =
                    (1..2 * POINTS + 1).map(|i| curve.at(i as f64 / (2 * POINTS + 1) as f64));
                meets_ends && others.all(|point| (self.off)(point) < within)
            })
            .or_else(|| self.spline(advancing(points), within))
    }

    /// A spline through more and more points of the edge, until it follows the edge between them
    /// too. The next points are looked for along the spline and not along the mesh. Where two edges
    /// cross, the mesh is too rough to tell them apart, but the spline comes from further away.
    fn spline(&self, mut points: Vec<DVec3>, within: f64) -> Option<Curve> {
        while points.len() <= MOST_POINTS {
            let spline = Spline::through(&points)?;
            let between = spline.between(&points);
            if between.iter().all(|point| (self.off)(*point) < within) {
                return Some(Curve::Spline(spline));
            }
            let settled: Vec<DVec3> = between.iter().map(|point| (self.onto)(*point)).collect();
            let last = points.pop()?;
            points = points
                .into_iter()
                .zip(settled)
                .flat_map(|(a, b)| [a, b])
                .collect();
            points.push(last);
        }
        None
    }
}

/// Leaves out the points where the edge would run back. The mesh can go a little past a corner that
/// was calculated, and return to it.
fn advancing(points: Vec<DVec3>) -> Vec<DVec3> {
    let mut kept: Vec<DVec3> = Vec::new();
    for point in points {
        // The end always stays, as it is the last to come. What is ahead of it has to go.
        while let [.., before, last] = kept[..]
            && (last - before).dot(point - last) <= 0.0
        {
            kept.pop();
        }
        kept.push(point);
    }
    kept
}

fn line(points: &[DVec3]) -> Option<Curve> {
    let (from, to) = (points[0], points[points.len() - 1]);
    // An edge that comes back to where it started is none.
    (from.distance(to) > 0.5 * from.distance(points[points.len() / 2]))
        .then_some(Curve::Line { from, to })
}

fn circle_through(points: &[DVec3]) -> Option<Curve> {
    let (start, end) = (points[0], points[points.len() - 1]);
    let middle = points.iter().sum::<DVec3>() / points.len() as f64;
    let [flat, ..] = directions(points.iter().map(|point| *point - middle));
    // The edge runs anticlockwise as seen against the axis.
    let turned: DVec3 = (points.windows(2))
        .map(|pair| (pair[0] - middle).cross(pair[1] - middle))
        .sum();
    let axis = crate::surface::straight(if turned.dot(flat) < 0.0 { -flat } else { flat });
    let (x, y) = axis.any_orthonormal_pair();
    let across: Vec<DVec2> = (points.iter())
        .map(|point| DVec2::new((*point - middle).dot(x), (*point - middle).dot(y)))
        .collect();
    let (center, radius) = circle(&across)?;
    let center = middle + center.x * x + center.y * y;
    let whole = Circle {
        center,
        axis,
        out: x,
        radius,
        angle: TAU,
    };
    whole.between(start, end).map(Curve::Circle)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITHIN: f64 = 1e-4;

    /// The curve of an edge that is given exactly. A point is moved onto it by trying all of it.
    fn curve_along(edge: impl Fn(f64) -> DVec3) -> Curve {
        let onto = |point: DVec3| {
            let off = |t: f64| edge(t).distance_squared(point);
            let (mut best, mut reach) = (0.5, 0.5);
            while reach > 1e-12 {
                let tries =
                    (-20..=20).map(|i| (best + f64::from(i) * reach / 20.0).clamp(0.0, 1.0));
                best = tries.min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap();
                reach *= 0.2;
            }
            edge(best)
        };
        let roughly = &edge;
        let off = |point: DVec3| onto(point).distance(point);
        let course = Course { roughly, onto, off };
        course.curve(WITHIN).unwrap()
    }

    fn along(t: f64) -> DVec3 {
        let (sin, cos) = (1.0 + 4.0 * t).sin_cos();
        DVec3::new(1.0 + 6.0 * cos, 2.0, 3.0 - 6.0 * sin)
    }

    #[test]
    fn a_line_is_a_line() {
        let found = curve_along(|t| DVec3::new(1.0, 2.0 + 5.0 * t, 3.0));
        assert!(matches!(found, Curve::Line { .. }), "{found:?}");
    }

    #[test]
    fn a_circle_runs_from_the_start_to_the_end() {
        let Curve::Circle(circle) = curve_along(along) else {
            panic!("no circle")
        };
        assert!((circle.radius - 6.0).abs() < 1e-9);
        assert!((circle.angle - 4.0).abs() < 1e-9);
        for t in [0.0, 0.3, 1.0] {
            assert!(Curve::Circle(circle).at(t).distance(along(t)) < 1e-9);
        }
    }

    #[test]
    fn a_whole_circle_ends_where_it_starts() {
        let Curve::Circle(circle) = curve_along(|t: f64| {
            let (sin, cos) = (TAU * (t % 1.0)).sin_cos();
            DVec3::new(3.0 * cos, 3.0 * sin, 0.0)
        }) else {
            panic!("no circle")
        };
        assert_eq!((circle.angle, circle.axis), (TAU, DVec3::Z));
    }

    #[test]
    fn anything_else_is_a_spline_that_stays_close() {
        let edge = |t: f64| DVec3::new(8.0 * t, (3.0 * t).sin(), (2.0 * t).exp());
        let found = curve_along(edge);
        assert!(matches!(found, Curve::Spline(_)), "{found:?}");
        for i in 0..=100 {
            let point = found.at(f64::from(i) / 100.0);
            let off = (0..=10_000).map(|i| edge(f64::from(i) / 1e4).distance(point));
            // The steps along the edge are 0.0015 long at most.
            assert!(off.fold(f64::MAX, f64::min) < 1e-3, "{point}");
        }
    }
}

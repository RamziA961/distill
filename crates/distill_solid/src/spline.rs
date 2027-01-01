//! Smooth curves through points, for the edges that are neither lines nor circles.

use glam::DVec3;
use nalgebra::DMatrix;

use crate::path::lengths;

/// A smooth curve through points, as a cubic B-spline. STEP files describe such curves in the same
/// way.
#[derive(Clone, Debug)]
pub(crate) struct Spline {
    /// The points that the curve is pulled towards. It starts at the first and ends at the last.
    pub controls: Vec<DVec3>,
    /// Where each piece of the curve ends. Each is there only once, also the first and the last.
    pub knots: Vec<f64>,
}

impl Spline {
    /// The degree of every piece.
    pub const DEGREE: usize = 3;

    /// How many times the first and the last knot count. The curve only starts at its first control
    /// point, and ends at the last, if this is one more than the degree.
    pub const TIMES_AT_ENDS: usize = Self::DEGREE + 1;

    /// The curve through all of `points`, of which there are at least four. Nothing has to say in
    /// which direction it starts: its first two pieces are one, and so are the last two, and the
    /// points then leave only one answer.
    pub(crate) fn through(points: &[DVec3]) -> Option<Self> {
        let count = points.len();
        if count <= Self::DEGREE {
            return None;
        }
        let places = lengths(points);
        let mut knots = vec![places[0]];
        knots.extend(&places[2..count - 2]);
        knots.push(places[count - 1]);
        let mut spline = Self {
            controls: vec![DVec3::ZERO; count],
            knots,
        };
        let mut matrix = DMatrix::zeros(count, count);
        for (row, place) in places.iter().enumerate() {
            let (first, weights) = spline.weights(*place);
            for (i, weight) in weights.into_iter().enumerate() {
                matrix[(row, first + i)] = weight;
            }
        }
        let wanted = DMatrix::from_fn(count, 3, |row, axis| points[row][axis]);
        let found = matrix.lu().solve(&wanted)?;
        for (i, control) in spline.controls.iter_mut().enumerate() {
            *control = DVec3::from_array([0, 1, 2].map(|axis| found[(i, axis)]));
        }
        spline
            .controls
            .iter()
            .all(|control| control.is_finite())
            .then_some(spline)
    }

    /// The point at the part `t` of the curve, from 0 to 1.
    pub fn at(&self, t: f64) -> DVec3 {
        let (start, end) = (self.knots[0], self.knots[self.knots.len() - 1]);
        let (first, weights) = self.weights(start + t * (end - start));
        (self.controls[first..].iter().zip(weights))
            .map(|(control, weight)| weight * *control)
            .sum()
    }

    /// The points of the curve halfway between each two of `points`, which it was made from.
    pub(crate) fn between(&self, points: &[DVec3]) -> Vec<DVec3> {
        let places = lengths(points);
        let all = places[places.len() - 1];
        (places.windows(2))
            .map(|pair| self.at(0.5 * (pair[0] + pair[1]) / all))
            .collect()
    }

    /// How much each control point counts at `place`: the number of the first that does, and the
    /// weights of that one and the next three. This is the method of Cox and de Boor.
    fn weights(&self, place: f64) -> (usize, [f64; Spline::TIMES_AT_ENDS]) {
        let pieces = self.knots.len() - 1;
        let piece = (self.knots.partition_point(|knot| *knot <= place)).clamp(1, pieces) - 1;
        // The first and the last knot count as often as `TIMES_AT_ENDS` says.
        let knot = |i: isize| self.knots[(piece as isize + i).clamp(0, pieces as isize) as usize];
        let mut weights = [0.0; Spline::TIMES_AT_ENDS];
        weights[0] = 1.0;
        for degree in 1..=Self::DEGREE {
            let mut saved = 0.0;
            for (i, weight) in weights[..degree].iter_mut().enumerate() {
                let i = i as isize;
                let (right, left) = (knot(i + 1), knot(i + 1 - degree as isize));
                let share = *weight / (right - left);
                *weight = saved + (right - place) * share;
                saved = (place - left) * share;
            }
            weights[degree] = saved;
        }
        (piece, weights)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A turn of a screw line, which no cubic curve follows exactly.
    fn screw_line(t: f64) -> DVec3 {
        let (sin, cos) = (5.0 * t).sin_cos();
        DVec3::new(6.0 * cos, 6.0 * sin, 4.0 * t)
    }

    fn through(count: usize) -> (Vec<DVec3>, Spline) {
        let last = (count - 1) as f64;
        let points: Vec<DVec3> = (0..count).map(|i| screw_line(i as f64 / last)).collect();
        let spline = Spline::through(&points).unwrap();
        (points, spline)
    }

    #[test]
    fn a_spline_goes_through_its_points() {
        for count in [4, 5, 6, 9, 33] {
            let (points, spline) = through(count);
            // The points are evenly spaced, so they are at even parts of the curve.
            for (i, point) in points.iter().enumerate() {
                let at = spline.at(i as f64 / (count - 1) as f64);
                assert!(at.distance(*point) < 1e-9, "{at} is not {point}");
            }
        }
    }

    #[test]
    fn a_spline_follows_a_curve_also_at_its_ends() {
        let (_, spline) = through(65);
        for i in 0..=1000 {
            let t = f64::from(i) / 1000.0;
            let off = spline.at(t).distance(screw_line(t));
            assert!(off < 1e-4, "{off} off at {t}");
        }
    }

    #[test]
    fn three_points_are_too_few() {
        assert!(Spline::through(&[DVec3::ZERO, DVec3::X, DVec3::Y]).is_none());
    }
}

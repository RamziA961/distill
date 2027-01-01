//! Straight lines from one point to the next, such as the border between two faces of a mesh.

use glam::DVec3;

/// Some points, joined by straight lines.
pub(crate) struct Path {
    points: Vec<DVec3>,
    /// How far along each point is.
    along: Vec<f64>,
}

impl Path {
    /// The path that goes through `points`, in this order.
    pub fn through(points: Vec<DVec3>) -> Self {
        let along = lengths(&points);
        Self { points, along }
    }

    /// The points that it goes through.
    pub fn points(&self) -> &[DVec3] {
        &self.points
    }

    /// How long the whole path is.
    pub fn length(&self) -> f64 {
        self.along[self.along.len() - 1]
    }

    /// How far `point` is from the nearest point of the path.
    pub fn distance(&self, point: DVec3) -> f64 {
        (self.points.array_windows())
            .map(|piece| distance_to_piece(*piece, point))
            .fold(f64::INFINITY, f64::min)
    }

    /// The point at the part `t` of the path, from 0 to 1.
    pub fn at(&self, t: f64) -> DVec3 {
        let place = t * self.length();
        let next =
            (self.along.partition_point(|along| *along < place)).clamp(1, self.points.len() - 1);
        let (from, to) = (self.along[next - 1], self.along[next]);
        let part = if to > from {
            (place - from) / (to - from)
        } else {
            0.0
        };
        self.points[next - 1].lerp(self.points[next], part)
    }
}

/// How far along each of `points` is, if straight lines go from one to the next.
pub(crate) fn lengths(points: &[DVec3]) -> Vec<f64> {
    let mut lengths = vec![0.0];
    for [from, to] in points.array_windows() {
        lengths.push(lengths[lengths.len() - 1] + from.distance(*to));
    }
    lengths
}

/// How far `point` is from the straight line between two others.
pub(crate) fn distance_to_piece([from, to]: [DVec3; 2], point: DVec3) -> f64 {
    let along = to - from;
    let part = (point - from).dot(along) / along.length_squared().max(f64::MIN_POSITIVE);
    point.distance(from + part.clamp(0.0, 1.0) * along)
}

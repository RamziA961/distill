//! Finds the numbers that describe a surface, such as a radius, from points on it.
//!
//! A first guess comes from solving simple equations. [`refined`] then improves all the numbers
//! together, a little at a time, until the surface is as close to the points as it gets.

use glam::{DVec2, DVec3};
use nalgebra::{Matrix3, SMatrix, SVector, SymmetricEigen, Vector3};

/// The most times that the numbers are improved.
const ROUNDS: usize = 40;

/// Something described by `N` numbers that can each be changed a little.
pub(crate) trait Adjustable<const N: usize>: Copy {
    /// The distance from `point` to the surface, which is negative on one side.
    fn distance(&self, point: DVec3) -> f64;
    /// The same with each number changed by a little.
    fn adjusted(&self, by: &[f64; N]) -> Self;
}

/// Improves `start` until it is as close to `points` as it gets. This is the method of Levenberg
/// and Marquardt: it goes straight for the best numbers where that works, and takes smaller, safer
/// steps where it does not. It stops when a round gains less than the part `least_gain` of what the
/// points are still off.
pub(crate) fn refined<const N: usize, T: Adjustable<N>>(
    start: T,
    points: &[DVec3],
    least_gain: f64,
) -> T {
    /// How much each number is changed to see what that does.
    const SMALL: f64 = 1e-6;
    let cost = |surface: &T| -> f64 { points.iter().map(|p| surface.distance(*p).powi(2)).sum() };
    let mut best = start;
    let mut now = cost(&best);
    let mut caution = 1e-6;
    for _ in 0..ROUNDS {
        let nudged: [[T; 2]; N] = std::array::from_fn(|number| {
            [SMALL, -SMALL].map(|by| {
                let mut change = [0.0; N];
                change[number] = by;
                best.adjusted(&change)
            })
        });
        let mut pull = SVector::<f64, N>::zeros();
        let mut bend = SMatrix::<f64, N, N>::zeros();
        for point in points {
            let off = best.distance(*point);
            let slope = SVector::<f64, N>::from_fn(|number, _| {
                let [more, less] = &nudged[number];
                (more.distance(*point) - less.distance(*point)) / (2.0 * SMALL)
            });
            pull += slope * off;
            bend += slope * slope.transpose();
        }
        let before = now;
        while caution < 1e6 {
            let mut careful = bend;
            for number in 0..N {
                careful[(number, number)] += caution * bend[(number, number)] + 1e-12;
            }
            let next = (careful.cholesky())
                .map(|solver| -solver.solve(&pull))
                .map(|change| best.adjusted(&change.into()))
                .map(|next| (next, cost(&next)))
                .filter(|(_, cost)| *cost < now);
            if let Some((next, cost)) = next {
                (best, now) = (next, cost);
                caution = (0.1 * caution).max(1e-12);
                break;
            }
            caution *= 10.0;
        }
        if before - now <= least_gain * before {
            break;
        }
    }
    best
}

/// The three main directions of `vectors`, from the one that they reach along the least to the one
/// that they reach along the most.
pub(crate) fn directions(vectors: impl Iterator<Item = DVec3>) -> [DVec3; 3] {
    let mut sum = Matrix3::zeros();
    for vector in vectors {
        let vector = column(vector);
        sum += vector * vector.transpose();
    }
    sorted(sum)
}

/// The eigenvectors of `matrix`, from the smallest eigenvalue to the largest.
fn sorted(matrix: Matrix3<f64>) -> [DVec3; 3] {
    let found = SymmetricEigen::new(matrix);
    let mut order = [0, 1, 2];
    order.sort_by(|a, b| found.eigenvalues[*a].total_cmp(&found.eigenvalues[*b]));
    order.map(|i| vector(&found.eigenvectors.column(i).into_owned()).normalize())
}

/// The point that is nearest to all the planes that touch a surface at `points`, where it faces
/// along `normals`. For a cone, this is its tip.
pub(crate) fn common_point(points: &[DVec3], normals: &[DVec3]) -> Option<DVec3> {
    let middle = points.iter().sum::<DVec3>() / points.len() as f64;
    let rows = (points.iter().zip(normals)).map(|(p, n)| (column(*n), n.dot(*p - middle)));
    Some(middle + vector(&least_squares(rows)?))
}

/// The axis that all the normals of something round pass through: a point on it, and its
/// direction. It is the direction that fits best, also if there is no such axis.
pub(crate) fn common_axis(points: &[DVec3], normals: &[DVec3]) -> Option<(DVec3, DVec3)> {
    // A normal n at p is a line. With m = p × n, the line meets the axis with the direction a and
    // the moment b if a·m + b·n = 0. For a given a, the best b follows, which leaves an equation
    // for a alone.
    let middle = points.iter().sum::<DVec3>() / points.len() as f64;
    let [mut nn, mut mn, mut mm] = [Matrix3::zeros(); 3];
    for (point, normal) in points.iter().zip(normals) {
        let m = column((*point - middle).cross(*normal));
        let n = column(*normal);
        nn += n * n.transpose();
        mn += m * n.transpose();
        mm += m * m.transpose();
    }
    let from_direction = -nn.try_inverse()? * mn.transpose();
    let [direction, ..] = sorted(mm + mn * from_direction);
    let moment = vector(&(from_direction * column(direction)));
    Some((middle + direction.cross(moment), direction))
}

/// The middle and the radius of the circle nearest to `points`.
pub(crate) fn circle(points: &[DVec2]) -> Option<(DVec2, f64)> {
    let middle = points.iter().sum::<DVec2>() / points.len() as f64;
    let rows = points.iter().map(|point| {
        let point = *point - middle;
        let row = Vector3::new(2.0 * point.x, 2.0 * point.y, 1.0);
        (row, point.length_squared())
    });
    let found = least_squares(rows)?;
    let center = DVec2::new(found.x, found.y);
    let squared = found.z + center.length_squared();
    (squared > 0.0).then(|| (middle + center, squared.sqrt()))
}

/// The line `a + b x` nearest to points, each given by its `x` and its value there: `a` and `b`.
pub(crate) fn line(points: impl Iterator<Item = (f64, f64)> + Clone) -> Option<(f64, f64)> {
    let count = points.clone().count() as f64;
    let (x, y) = (points.clone()).fold((0.0, 0.0), |(x, y), point| (x + point.0, y + point.1));
    let (x, y) = (x / count, y / count);
    let (xx, xy) = points.fold((0.0, 0.0), |(xx, xy), point| {
        let from = point.0 - x;
        (xx + from * from, xy + from * (point.1 - y))
    });
    (xx > 1e-12).then_some((y - xy / xx * x, xy / xx))
}

/// The `N` numbers that come closest to solving all of `rows`. In each row, the numbers are
/// multiplied by the vector, and should add up to the value beside it.
pub(crate) fn least_squares<const N: usize>(
    rows: impl Iterator<Item = (SVector<f64, N>, f64)>,
) -> Option<SVector<f64, N>> {
    let mut matrix = SMatrix::<f64, N, N>::zeros();
    let mut values = SVector::<f64, N>::zeros();
    for (row, value) in rows {
        matrix += row * row.transpose();
        values += row * value;
    }
    let found = matrix.cholesky()?.solve(&values);
    found
        .iter()
        .all(|number| number.is_finite())
        .then_some(found)
}

fn column(vector: DVec3) -> Vector3<f64> {
    vector.to_array().into()
}

fn vector(column: &Vector3<f64>) -> DVec3 {
    DVec3::from_array((*column).into())
}

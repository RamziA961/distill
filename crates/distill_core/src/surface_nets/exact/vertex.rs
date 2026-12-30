//! Places the vertex of a sheet at the point nearest to the planes that touch the surface around
//! it. Everything here is relative to the sheet's cell, whose sides are 1.

use glam::{Mat3, Vec3};

use super::crossings::Plane;

/// How firmly the planes must hold a direction for it to count, compared with the firmest one. On a
/// curved surface they face slightly different ways, which is not a sharp edge.
const LEAST_FIRMNESS: f32 = 0.02;

/// How far outside its cell a vertex may be because of rounding, in voxels.
const ROUNDING: f32 = 0.001;

/// How far from the middle of a cell its sharp edge or the tip of its corner may be, in voxels. This
/// takes in the cells around it.
const REACH: f32 = 1.5;

/// The point nearest to `planes`, or `None` if there are none.
///
/// It starts from the middle of the crossings, and adds one direction at a time, the firmest first,
/// for as long as the vertex stays in its cell: one for a face, two for an edge, three for a
/// corner. If an edge or the tip of a corner is just outside, the vertex goes there all the same.
/// The next cell may not know of it, because the faces can meet in a cell without all of them
/// crossing its sides. The edge would then have a notch.
pub(super) fn nearest_to(planes: &[Plane]) -> Option<Vec3> {
    if planes.is_empty() {
        return None;
    }
    let middle = planes.iter().map(|plane| plane.point).sum::<Vec3>() / planes.len() as f32;
    let mut matrix = Mat3::ZERO;
    let mut right = Vec3::ZERO;
    for Plane { point, normal } in planes {
        matrix += Mat3::from_cols(normal * normal.x, normal * normal.y, normal * normal.z);
        right += normal * normal.dot(point - middle);
    }
    let directions = firmest_first(matrix);
    let largest = directions[0].firmness;

    let (mut vertex, mut sum) = (middle, middle);
    for (count, next) in directions.iter().enumerate() {
        // Without a slope anywhere, no direction is firm.
        if next.firmness <= LEAST_FIRMNESS * largest {
            break;
        }
        sum += next.along * next.along.dot(right) / next.firmness;
        let from_middle = (sum - 0.5).abs().max_element();
        let is_near = from_middle < REACH;
        if from_middle <= 0.5 + ROUNDING {
            vertex = sum;
        } else if count == 1 {
            // This point of the edge is outside the cell, but another may be inside.
            let edge = directions[0].along.cross(next.along);
            let otherwise = if is_near { sum } else { vertex };
            vertex = slid_into_cell(sum, edge).unwrap_or(otherwise);
        } else if count == 2 && is_near {
            vertex = sum;
        }
    }
    Some(vertex)
}

/// Where the line through `point`, which is outside the cell, first enters the cell when it is
/// followed along `along`. This is `None` if it misses the cell.
fn slid_into_cell(point: Vec3, along: Vec3) -> Option<Vec3> {
    // Do not divide by zero where the line runs along a side of the cell.
    let safe = Vec3::select(
        along.abs().cmplt(Vec3::splat(1e-9)),
        Vec3::splat(1e-9),
        along,
    );
    let (one, other) = (-point / safe, (1.0 - point) / safe);
    let enters = one.min(other).max_element();
    let leaves = one.max(other).min_element();
    (enters <= leaves).then(|| point + along * 0f32.clamp(enters, leaves))
}

/// A direction in which planes hold a point.
#[derive(Clone, Copy, Debug)]
struct Direction {
    along: Vec3,
    /// How firmly they hold it: an eigenvalue of their matrix.
    firmness: f32,
}

/// The eigenvectors of a symmetric matrix, the one with the largest eigenvalue first.
///
/// This is Jacobi's method. Each turn makes one pair of axes independent of each other, and five
/// rounds over the three pairs are enough for a float.
fn firmest_first(mut matrix: Mat3) -> [Direction; 3] {
    let mut vectors = Mat3::IDENTITY;
    for _ in 0..5 {
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            let shared = matrix.col(i)[j];
            if shared.abs() < 1e-9 {
                continue;
            }
            let theta = (matrix.col(j)[j] - matrix.col(i)[i]) / (2.0 * shared);
            let tan = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let cos = 1.0 / (tan * tan + 1.0).sqrt();
            let sin = tan * cos;
            let mut rotation = Mat3::IDENTITY;
            rotation.col_mut(i)[i] = cos;
            rotation.col_mut(j)[j] = cos;
            rotation.col_mut(j)[i] = sin;
            rotation.col_mut(i)[j] = -sin;
            matrix = rotation.transpose() * matrix * rotation;
            vectors *= rotation;
        }
    }
    let mut directions = [0, 1, 2].map(|i| Direction {
        along: vectors.col(i),
        firmness: matrix.col(i)[i],
    });
    directions.sort_by(|one, other| other.firmness.total_cmp(&one.firmness));
    directions
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plane through `point`, facing along `normal`.
    fn plane(point: [f32; 3], normal: [f32; 3]) -> Plane {
        Plane {
            point: point.into(),
            normal: Vec3::from(normal).normalize(),
        }
    }

    #[test]
    fn three_faces_meet_in_a_corner() {
        let planes = [
            plane([0.2, 0.0, 0.0], [1.0, 0.0, 0.0]),
            plane([0.0, 0.7, 0.0], [0.0, 1.0, 0.0]),
            plane([0.0, 0.0, 0.4], [0.0, 0.0, 1.0]),
        ];
        let vertex = nearest_to(&planes).unwrap();
        assert!(vertex.distance(Vec3::new(0.2, 0.7, 0.4)) < 1e-5, "{vertex}");
    }

    /// Two faces only say where the edge is, and not where along it. The vertex has to stay in its
    /// cell all the same.
    #[test]
    fn a_vertex_on_an_edge_stays_in_its_cell() {
        let planes = [
            plane([0.5, 0.0, 0.0], [1.0, 0.0, 0.2]),
            plane([0.0, 0.5, 0.9], [0.0, 1.0, 0.2]),
        ];
        let vertex = nearest_to(&planes).unwrap();
        for Plane { point, normal } in planes {
            let off = normal.dot(vertex - point);
            assert!(off.abs() < 1e-5, "{vertex} is off by {off}");
        }
        let far = (vertex - 0.5).abs().max_element();
        assert!(far <= 0.5 + ROUNDING, "{vertex}");
    }

    #[test]
    fn a_surface_without_a_slope_keeps_the_middle() {
        let flat = |x| Plane {
            point: Vec3::new(x, 0.5, 0.5),
            normal: Vec3::ZERO,
        };
        let vertex = nearest_to(&[flat(0.2), flat(0.6)]).unwrap();
        assert!(vertex.distance(Vec3::new(0.4, 0.5, 0.5)) < 1e-6, "{vertex}");
        assert!(nearest_to(&[]).is_none());
    }
}

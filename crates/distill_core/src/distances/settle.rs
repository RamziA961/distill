//! Moves points onto the surface.

use glam::Vec3;

use super::{Distances, Probe};

/// The most times that a point is moved.
const MOVES: usize = 12;

impl<S: Distances> Probe<'_, S> {
    /// How close to the surface [`onto_surface`](Self::onto_surface) brings a point, in voxels.
    pub const SETTLED: f32 = 1e-4;

    /// Moves each of `points` onto the surface, with Newton's method along the slope. A point never
    /// ends up more than a voxel away, and stays where it was closest.
    ///
    /// # Errors
    ///
    /// If the surface cannot give a distance.
    pub async fn onto_surface(&mut self, points: Vec<Vec3>) -> Result<Vec<Vec3>, S::Error> {
        let voxel = self.voxel;
        let mut moving: Vec<Moving> = (points.iter().enumerate())
            .map(|(number, &start)| Moving {
                number,
                start,
                at: start,
                closest: f32::INFINITY,
            })
            .collect();
        let mut settled = points;
        for moves in 0..=MOVES {
            let at: Vec<Vec3> = moving.iter().map(|point| point.at).collect();
            let mut distances = self.distances(&at).await?;
            for (point, distance) in moving.iter_mut().zip(&distances) {
                if distance.abs() < point.closest {
                    point.closest = distance.abs();
                    settled[point.number] = point.at;
                }
            }
            // Most points are close enough at once, so only the others need a slope.
            let is_far = |distance: f32| distance.abs() >= Self::SETTLED * voxel;
            let mut far = distances.iter().map(|distance| is_far(*distance));
            moving.retain(|_| far.next() == Some(true));
            distances.retain(|distance| is_far(*distance));
            if moving.is_empty() || moves == MOVES {
                break;
            }
            let at: Vec<Vec3> = moving.iter().map(|point| point.at).collect();
            let slopes = self.slopes(&at).await?;
            for ((point, distance), slope) in moving.iter_mut().zip(distances).zip(slopes) {
                let steepness = slope.length().max(1e-6);
                // Where the field is flatter than a true distance, this would go too far in one move.
                let by = (distance / steepness).clamp(-0.5 * voxel, 0.5 * voxel);
                let moved = point.at - by * slope / steepness - point.start;
                point.at = point.start + moved.clamp_length_max(voxel);
            }
        }
        Ok(settled)
    }
}

/// A point that is not on the surface yet.
struct Moving {
    /// Its position in the list of points.
    number: usize,
    start: Vec3,
    at: Vec3,
    /// The smallest distance that it has had so far.
    closest: f32,
}

//! Asks for the distance to a surface at any point, and not only at the voxels of a grid.
//!
//! [`Distances`] is what can be asked, such as the steps of an object running on the GPU. [`Probe`]
//! works out more from it: which way the surface faces, and the nearest point on it.

mod settle;

use glam::Vec3;

/// How far to each side of a point the slope is measured, in voxels. Much less, and the distances
/// are too alike for a float to tell apart. Much more, and it takes in the other side of a sharp
/// edge.
pub(crate) const SLOPE_REACH: f32 = 0.02;

/// Something that knows the distance to a surface at any point, and not only at the voxels of a
/// grid.
#[expect(
    async_fn_in_trait,
    reason = "whether the future can be sent to another thread is up to each implementation"
)]
pub trait Distances {
    /// Why it could not say.
    type Error;

    /// The distance at each of `points`, negative in the solid. Many points are asked for at once,
    /// so that a GPU can work on all of them together.
    async fn at(&mut self, points: &[Vec3]) -> Result<Vec<f32>, Self::Error>;
}

/// How the distance changes along a line through a point. Beside an edge, it can change in one way
/// before the point and in another after it.
#[derive(Clone, Copy, Debug)]
pub struct Change {
    /// The distance at the point.
    pub here: f32,
    /// How fast it changes on the way to the point, which is 1 along the slope of a true distance.
    pub before: f32,
    /// The same, going on from the point.
    pub after: f32,
}

/// Asks a surface for more than distances: which way it faces, and where its nearest point is.
pub struct Probe<'a, S> {
    surface: &'a mut S,
    /// The width of a voxel, in model units.
    voxel: f32,
}

impl<'a, S: Distances> Probe<'a, S> {
    /// Asks about `surface`. Its details should be no smaller than `voxel`, in model units.
    pub fn new(surface: &'a mut S, voxel: f32) -> Self {
        Self { surface, voxel }
    }

    /// The width of a voxel, in model units.
    pub(crate) fn voxel(&self) -> f32 {
        self.voxel
    }

    /// The distance at each of `points`.
    ///
    /// # Errors
    ///
    /// If the surface cannot give a distance. This is so for the other questions too.
    pub async fn distances(&mut self, points: &[Vec3]) -> Result<Vec<f32>, S::Error> {
        self.surface.at(points).await
    }

    /// The distance at each of `points`, and how it changes there along a direction. Each point
    /// comes with its own direction, which has a length of 1.
    ///
    /// # Errors
    ///
    /// If the surface cannot give a distance.
    pub async fn across(&mut self, points: &[(Vec3, Vec3)]) -> Result<Vec<Change>, S::Error> {
        let reach = SLOPE_REACH * self.voxel;
        let asked: Vec<Vec3> = (points.iter())
            .flat_map(|(at, along)| [*at, *at - reach * *along, *at + reach * *along])
            .collect();
        let distances = self.distances(&asked).await?;
        Ok((distances.as_chunks().0.iter())
            .map(|[here, before, after]| Change {
                here: *here,
                before: (here - before) / reach,
                after: (after - here) / reach,
            })
            .collect())
    }

    /// How the distance changes at each of `points` along each axis. It points out of the solid,
    /// and its length is 1 if the distances are true ones.
    ///
    /// # Errors
    ///
    /// If the surface cannot give a distance.
    pub async fn slopes(&mut self, points: &[Vec3]) -> Result<Vec<Vec3>, S::Error> {
        let reach = SLOPE_REACH * self.voxel;
        let sides: Vec<Vec3> = (points.iter())
            .flat_map(|point| {
                Vec3::AXES.into_iter().flat_map(move |axis| {
                    let side = reach * axis;
                    [point + side, point - side]
                })
            })
            .collect();
        let distances = self.distances(&sides).await?;
        Ok((distances.as_chunks().0.iter())
            .map(|[right, left, up, down, front, back]| {
                Vec3::new(right - left, up - down, front - back) / (2.0 * reach)
            })
            .collect())
    }
}

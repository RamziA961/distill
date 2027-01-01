//! What can be in the way of a solid.

use glam::DVec3;

use crate::recognise::Place;

/// Why there is no solid of a model.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Problem {
    /// A place lies on no known surface.
    #[error("The surface at {} is neither flat nor round.", at(&.0.point))]
    NotRecognised(Place),
    /// There is nothing to build.
    #[error("The model is empty.")]
    Empty,
    /// The mesh has no clear inside. It is open there, more than two triangles share a side, or one
    /// faces the wrong way.
    #[error(
        "The mesh has no clear inside. At {} it is open, or a triangle faces the wrong way.",
        at(.0)
    )]
    Open(DVec3),
    /// The faces around a corner do not meet in one point.
    #[error("The faces around the corner at {} do not meet.", at(.0))]
    Corner(DVec3),
    /// The two faces beside an edge do not meet along a curve.
    #[error("The faces beside the edge at {} do not meet.", at(.0))]
    Edge(DVec3),
    /// Two edges of a face cross there.
    #[error("Two edges cross at {}.", at(.0))]
    Crossing(DVec3),
    /// The model is not where the face is. Something there is too small to be recognised.
    #[error(
        "The model is {by:.1e} away from its face at {}. There may be a detail that is too small \
         for this resolution.",
        at(point)
    )]
    Off {
        point: DVec3,
        /// How far the model is from the face there.
        by: f64,
    },
    /// The model gives no distance there, so nothing can be said about that place.
    #[error("The model gives no distance at {}.", at(.0))]
    Unclear(DVec3),
    /// The model has a surface there, and the solid has no face.
    #[error("The model has a detail at {} that is too small for this resolution.", at(.0))]
    Missing(DVec3),
}

fn at(point: &DVec3) -> String {
    format!("({:.4}, {:.4}, {:.4})", point.x, point.y, point.z)
}

//! What can be in the way of a solid.

use glam::DVec3;

use crate::recognise::{Cause, Place};

/// Why there is no solid of a model.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Problem {
    /// A place lies on no known surface.
    #[error("{}", describe(.0))]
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
    #[error("The faces around the corner at {} do not meet in one point.", at(.0))]
    Corner(DVec3),
    /// The two faces beside an edge do not meet along a curve.
    #[error("The faces beside the edge at {} do not meet along one curve.", at(.0))]
    Edge(DVec3),
    /// Two edges of a face cross there.
    #[error("Two edges of a face cross at {}.", at(.0))]
    Crossing(DVec3),
    /// The model is not where the face is.
    #[error(
        "The model is {by:.2e} away from the face that was found at {}.",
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
    #[error("The model has a detail at {} that no face was found for.", at(.0))]
    Missing(DVec3),
}

impl Problem {
    /// What kind of problem it is.
    pub fn kind(&self) -> Kind {
        match self {
            Self::NotRecognised(place) => match place.cause {
                Cause::TooSmall => Kind::TooSmall,
                Cause::SoftSeam => Kind::SoftSeam,
                Cause::FreeShape => Kind::FreeShape,
            },
            Self::Empty => Kind::Empty,
            Self::Open(_) => Kind::Open,
            Self::Corner(_) => Kind::Corner,
            Self::Edge(_) => Kind::Edge,
            Self::Crossing(_) => Kind::Crossing,
            Self::Off { .. } => Kind::Off,
            Self::Unclear(_) => Kind::Unclear,
            Self::Missing(_) => Kind::Missing,
        }
    }

    /// Where it is, which is only unknown if there is no model at all.
    pub fn point(&self) -> Option<DVec3> {
        match self {
            Self::NotRecognised(place) => Some(place.point),
            Self::Empty => None,
            Self::Open(point)
            | Self::Corner(point)
            | Self::Edge(point)
            | Self::Crossing(point)
            | Self::Off { point, .. }
            | Self::Unclear(point)
            | Self::Missing(point) => Some(*point),
        }
    }
}

/// A kind of [`Problem`]. All problems of one kind have the same name, and the same usually solves
/// them, so this only has to be said once for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    TooSmall,
    SoftSeam,
    FreeShape,
    Empty,
    Open,
    Corner,
    Edge,
    Crossing,
    Off,
    Unclear,
    Missing,
}

impl Kind {
    /// What several of them are called.
    pub fn name(self) -> &'static str {
        match self {
            Self::TooSmall => "Tiny details",
            Self::SoftSeam => "Soft seams",
            Self::FreeShape => "Free shapes",
            Self::Empty => "Empty models",
            Self::Open => "Openings",
            Self::Corner => "Loose corners",
            Self::Edge => "Loose edges",
            Self::Crossing => "Crossed edges",
            Self::Off => "Misfit faces",
            Self::Unclear => "Unclear places",
            Self::Missing => "Missing faces",
        }
    }

    /// What is wrong at each of them, in a few words.
    pub fn meaning(self) -> &'static str {
        match self {
            Self::TooSmall => "Places that are too small or narrow to tell what shape they have",
            Self::SoftSeam => "Places where two shapes melt into each other",
            Self::FreeShape => "Places that are neither flat nor round",
            Self::Empty => "Models with nothing in them",
            Self::Open => "Places where it is not clear which side of the surface is the inside",
            Self::Corner => "Corners where the faces around them do not meet in one point",
            Self::Edge => "Edges where the two faces beside them do not meet along one curve",
            Self::Crossing => "Places where two edges of the same face cross",
            Self::Off => "Faces that do not lie where the surface of the model is",
            Self::Unclear => "Places where the model gives no distance",
            Self::Missing => "Details of the model that no face was found for",
        }
    }

    /// What usually solves them.
    pub fn help(self) -> &'static str {
        match self {
            Self::TooSmall => "Use a higher resolution, or make the detail larger or remove it.",
            Self::SoftSeam => {
                "Use a round fillet instead of a soft seam. If it is round already, use a \
                 higher resolution, as its radius has to be about four voxels."
            }
            Self::FreeShape => {
                "Only flat sides, cylinders, cones, balls and rings can be written. Use those \
                 instead, such as a round hole for an oval one. Gear teeth, threads and \
                 twisted shapes cannot be written."
            }
            Self::Empty => "Add a shape.",
            Self::Open => {
                "Two parts may touch there in only a point or a line. Move them apart, or further \
                 into each other."
            }
            Self::Corner | Self::Edge | Self::Crossing => {
                "A fillet or bevel may end exactly on another edge. Make one of them a little \
                 larger or smaller. A higher resolution can also help."
            }
            Self::Off | Self::Missing => {
                "A detail there may be too small. Use a higher resolution, or make the detail \
                 larger or remove it."
            }
            Self::Unclear => {
                "A script does not calculate a number there. It may divide by zero, or take the \
                 root of a negative number."
            }
        }
    }
}

fn describe(place: &Place) -> String {
    let what = match place.cause {
        Cause::TooSmall => "is too small for this resolution",
        Cause::SoftSeam => "is a soft seam, which is neither flat nor round",
        Cause::FreeShape => "is neither flat nor round",
    };
    let size = place.bounds.extent();
    format!(
        "The surface at {} {what}. That area is {:.2} x {:.2} x {:.2} large.",
        at(&place.point),
        size.x,
        size.y,
        size.z
    )
}

fn at(point: &DVec3) -> String {
    format!("({:.4}, {:.4}, {:.4})", point.x, point.y, point.z)
}

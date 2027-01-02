//! Problems as places to look at. [`in_mesh`] makes them from the check of a mesh, and [`in_solid`] from
//! what is in the way of a solid.

use bevy::prelude::*;
use distill_core::Triangle;

pub(super) mod in_mesh;
pub(super) mod in_solid;

/// A kind of problem that can be marked in the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An edge with only one triangle.
    Hole,
    /// An edge with more than two triangles.
    Crowded,
    /// An edge at which one triangle faces inwards.
    Turned,
    /// Two triangles that cut through each other.
    Crossing,
    /// Two triangles that lie on each other.
    Fold,
    /// A triangle that is hardly more than a line.
    Sliver,
    /// Something that is in the way of a solid.
    InSolid(distill_solid::Kind),
}

impl Kind {
    /// Whether these are marked before the user chooses. Whatever is in the way of a solid is, because
    /// that is what someone wants to know who looks for one.
    pub(super) fn is_marked_at_first(self) -> bool {
        matches!(self, Self::InSolid(_))
    }

    /// How much its colour covers the surface, from 0 to 1. What is wrong with a mesh is tiny, and has
    /// to stand out. A place without a face can be a whole side of the model, whose shape should still
    /// be seen.
    pub(super) fn opacity(self) -> f32 {
        match self {
            Self::InSolid(_) => 0.5,
            _ => 1.0,
        }
    }

    /// Its colour in the view, as linear red, green and blue.
    pub fn color(self) -> [f32; 3] {
        match self {
            Self::Hole => [1.0, 0.05, 0.05],
            Self::Crowded => [1.0, 0.05, 0.8],
            Self::Turned => [0.05, 0.35, 1.0],
            Self::Crossing => [1.0, 0.9, 0.05],
            Self::Fold => [1.0, 0.5, 0.0],
            Self::Sliver => [0.1, 0.8, 0.5],
            Self::InSolid(kind) => match kind {
                distill_solid::Kind::TooSmall => [1.0, 0.9, 0.05],
                distill_solid::Kind::SoftSeam => [1.0, 0.35, 0.0],
                distill_solid::Kind::FreeShape => [1.0, 0.05, 0.8],
                distill_solid::Kind::Corner => [0.05, 0.35, 1.0],
                distill_solid::Kind::Edge => [0.1, 0.8, 0.5],
                distill_solid::Kind::Unclear => [0.5, 0.1, 1.0],
                distill_solid::Kind::Empty
                | distill_solid::Kind::Open
                | distill_solid::Kind::Crossing
                | distill_solid::Kind::Off
                | distill_solid::Kind::Missing => [1.0, 0.05, 0.05],
            },
        }
    }
}

/// One place where something is wrong, in the units and space of the mesh.
pub struct Problem {
    /// The corners of the triangles that are wrong, or the ends of the edge that is. There are none if
    /// it is only a point.
    pub corners: Vec<Vec3>,
    /// The middle of it.
    pub center: Vec3,
    /// The direction from which it can be seen best. It is zero if there is none.
    pub outward: Vec3,
    /// How far apart its corners are.
    pub size: f32,
    /// The distance from which to look at it.
    pub from: f32,
}

impl Problem {
    /// How close the camera goes to the triangles or the edge of a mesh, as a multiple of their size.
    /// They are tiny, and the view should show what is around them.
    const AWAY: f32 = 20.0;

    fn new(corners: Vec<Vec3>, outward: Vec3) -> Self {
        let center = corners.iter().sum::<Vec3>() / corners.len() as f32;
        let furthest = corners.iter().map(|corner| corner.distance(center));
        let size = 2.0 * furthest.fold(0.0, f32::max);
        Self {
            size,
            from: Self::AWAY * size,
            center,
            corners,
            outward: outward.normalize_or_zero(),
        }
    }
}

/// The corners of `triangles`, one after another.
pub(super) fn corners(triangles: impl Iterator<Item = Triangle>) -> Vec<Vec3> {
    triangles.flat_map(|t| [t.a, t.b, t.c]).collect()
}

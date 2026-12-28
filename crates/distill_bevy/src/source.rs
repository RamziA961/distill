//! What an entity's field starts from, before the steps of its pipeline: a mesh, or nothing.

use bevy::prelude::*;
use distill_core::{Aabb, Bvh, WorkBox};

/// What an entity's field starts from. A mesh that is marked with [`crate::BvhTargetMarker`]
/// gets its own. An object without a mesh is given a blank one directly.
#[derive(Component, Clone, Debug)]
pub enum FieldSource {
    /// A mesh, as the BVH over its triangles.
    Mesh(Bvh),
    /// Nothing: a field with no surface, to which steps can add shapes.
    Blank(WorkBox),
}

impl FieldSource {
    /// The box that the grid is fitted to and that room is measured against, in model units.
    pub fn bounds(&self) -> Aabb {
        match self {
            Self::Mesh(bvh) => bvh.bounds(),
            Self::Blank(work_box) => work_box.bounds(),
        }
    }
}

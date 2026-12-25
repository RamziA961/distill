//! What an entity's field starts from, before its pipeline's steps: a mesh, or nothing.

use bevy::prelude::*;
use distill_core::{Aabb, Bvh, WorkBox};

/// What an entity's field starts from. A mesh's is built by [`crate::BvhPlugin`]; a blank
/// one is put on the entity in its place.
#[derive(Component, Clone, Debug)]
pub enum FieldSource {
    /// A mesh, by the BVH over its triangles.
    Mesh(Bvh),
    /// Nothing: a field with no surface, for steps to add shapes to.
    Blank(WorkBox),
}

impl FieldSource {
    /// The box the grid is fitted to, and room is measured against, in model units.
    pub fn bounds(&self) -> Aabb {
        match self {
            Self::Mesh(bvh) => bvh.bounds(),
            Self::Blank(work_box) => work_box.bounds(),
        }
    }
}

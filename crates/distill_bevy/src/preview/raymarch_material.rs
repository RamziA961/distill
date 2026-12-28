//! The material that draws a field by raymarching it.

use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::*,
    render::render_resource::{
        AsBindGroup, Face, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};

use super::{
    field_binding::{FieldBinding, field_material},
    section::SectionView,
};
use crate::preview::gpu_types::GpuSdfGrid;

/// Draws an SDF by sphere tracing it inside the box that has this material.
#[derive(Asset, Clone, Debug, TypePath)]
pub struct RaymarchMaterialExtension {
    /// The sparse field to draw, bound as `distill::sparse_field`.
    pub field: FieldBinding,

    /// Where the field sits in the entity's local space.
    pub grid: GpuSdfGrid,

    pub local_from_world: Mat4,

    pub world_from_local: Mat4,

    /// What the raymarcher draws: a [`super::PreviewView`], as the number that the shader uses
    /// for it.
    pub view: u32,

    /// The section plane, from [`SectionView`].
    pub section: GpuSection,

    /// Walls thinner than this are marked in the thin-wall view. It comes from
    /// [`super::ThinWalls`], and is in the grid's units.
    pub thin_wall: f32,

    /// How much steeper than a distance the field is. This comes from [`crate::SdfData`],
    /// limited by [`march_steepness`]. The march divides each step by it.
    pub steepness: f32,
}

/// The raymarcher's bindings, except its field's.
#[derive(AsBindGroup)]
#[doc(hidden)]
pub struct RaymarchValues {
    #[uniform(102)]
    grid: GpuSdfGrid,
    #[uniform(103)]
    local_from_world: Mat4,
    #[uniform(104)]
    world_from_local: Mat4,
    #[uniform(105)]
    view: u32,
    #[uniform(106)]
    section: GpuSection,
    #[uniform(107)]
    thin_wall: f32,
    #[uniform(108)]
    steepness: f32,
}

impl RaymarchMaterialExtension {
    fn values(&self) -> RaymarchValues {
        RaymarchValues {
            grid: self.grid,
            local_from_world: self.local_from_world,
            world_from_local: self.world_from_local,
            view: self.view,
            section: self.section,
            thin_wall: self.thin_wall,
            steepness: self.steepness,
        }
    }
}

field_material!(RaymarchMaterialExtension, values: RaymarchValues);

/// The most that a march slows down for a steep field. A field can be steeper than this, for
/// example where a script cut it with a jump. It is then marched with this much care, and the
/// shortest step keeps the march from getting stuck. Such a field can show holes.
pub const MAX_MARCH_STEEPNESS: f32 = 8.0;

/// What the march divides each step by, for a field that was `measured` to be this many times as
/// steep as a distance. This is at least 1, because a distance needs no correction, and at most
/// [`MAX_MARCH_STEEPNESS`].
pub fn march_steepness(measured: f32) -> f32 {
    if measured.is_nan() {
        return 1.0;
    }
    measured.clamp(1.0, MAX_MARCH_STEEPNESS)
}

/// [`SectionView`], in the form that the raymarcher reads it. The shader finds the plane in each
/// preview's grid in the same way as [`SectionView::point`].
#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct GpuSection {
    /// The direction that the plane faces.
    direction: Vec3,
    /// 1 if the section is shown.
    enabled: u32,
    position: f32,
    /// 1 if the side that `direction` points away from is cut away.
    flipped: u32,
}

impl From<SectionView> for GpuSection {
    fn from(section: SectionView) -> Self {
        Self {
            direction: section.direction,
            enabled: section.enabled.into(),
            position: section.position.clamp(0.0, 1.0),
            flipped: section.flipped.into(),
        }
    }
}

impl MaterialExtension for RaymarchMaterialExtension {
    fn fragment_shader() -> ShaderRef {
        "embedded://distill_bevy/shaders/raymarcher.frag.wesl".into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Shade the far side of the box, so that the camera can also be inside it.
        descriptor.primitive.cull_mode = Some(Face::Front);
        Ok(())
    }
}

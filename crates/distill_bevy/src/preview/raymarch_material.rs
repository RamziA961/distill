use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::*,
    render::render_resource::{
        AsBindGroup, Face, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};

use crate::gpu_types::GpuSdfGrid;

/// Draws an SDF by sphere tracing it inside the cuboid the material is put on.
#[derive(Asset, Clone, Debug, AsBindGroup, TypePath)]
pub struct RaymarchMaterialExtension {
    /// The field's values, one per voxel.
    #[texture(100, dimension = "3d")]
    #[sampler(101)]
    pub sdf_texture: Handle<Image>,

    /// Where the texture sits in the entity's local space.
    #[uniform(102)]
    pub grid: GpuSdfGrid,

    #[uniform(103)]
    pub local_from_world: Mat4,

    #[uniform(104)]
    pub world_from_local: Mat4,

    /// What the raymarcher draws: a [`PreviewView`] as the shader numbers it.
    #[uniform(105)]
    pub view: u32,
}

/// What the raymarched preview shows. One setting for every preview.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewView {
    /// The surface, lit like the mesh.
    #[default]
    Shaded,
    /// Every ray through the grid, coloured by how many times it sampled the field: blue for
    /// none, through green, to red at [`STEP_COUNT_SCALE`] or more. Misses are drawn too.
    StepCount,
}

/// Samples of the field at which the step-count view is fully red.
pub const STEP_COUNT_SCALE: u32 = 128;

impl PreviewView {
    /// The number the shader knows the view by.
    pub(crate) fn shader_value(self) -> u32 {
        match self {
            Self::Shaded => 0,
            Self::StepCount => 1,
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
        // Shade the far side of the cuboid so the camera can also be inside it.
        descriptor.primitive.cull_mode = Some(Face::Front);
        Ok(())
    }
}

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

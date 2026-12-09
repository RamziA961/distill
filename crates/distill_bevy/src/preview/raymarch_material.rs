use bevy::{
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::*,
    render::render_resource::{
        AsBindGroup, Face, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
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

    /// The section plane, from [`SectionView`].
    #[uniform(106)]
    pub section: GpuSection,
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

/// A plane through every preview's grid. The part of the model on one side of it is cut
/// away, and the plane shows the field where it crosses the grid: blue inside, orange
/// outside, darker away from the surface, with a line every [`SECTION_CONTOUR_VOXELS`] voxels
/// of distance and a white line on the surface itself. One setting for every preview.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct SectionView {
    pub enabled: bool,
    /// The axis the plane is square to, in the model's own space.
    pub axis: SectionAxis,
    /// Cuts away the side the axis points to, or the other side when set.
    pub flipped: bool,
    /// Where the plane crosses the grid along the axis, from 0 at its low side to 1 at its
    /// high side.
    pub position: f32,
}

impl Default for SectionView {
    fn default() -> Self {
        Self {
            enabled: false,
            axis: SectionAxis::X,
            flipped: false,
            position: 0.5,
        }
    }
}

/// An axis of the model's own space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SectionAxis {
    #[default]
    X,
    Y,
    Z,
}

impl SectionView {
    /// The unit normal of the plane that points to the side cut away, in the model's space.
    pub fn cut_normal(&self) -> Vec3 {
        let normal = self.axis.unit();
        if self.flipped { -normal } else { normal }
    }
}

impl SectionAxis {
    /// The unit vector along this axis.
    pub fn unit(self) -> Vec3 {
        match self {
            Self::X => Vec3::X,
            Self::Y => Vec3::Y,
            Self::Z => Vec3::Z,
        }
    }
}

/// Distance between the lines drawn on the section plane, in voxels.
pub const SECTION_CONTOUR_VOXELS: u32 = 8;

/// The section plane's colour inside the solid at the surface, in linear light. It darkens
/// away from the surface.
pub const SECTION_INSIDE_COLOR: [f32; 3] = [0.10, 0.30, 0.90];

/// The section plane's colour outside the solid at the surface, in linear light.
pub const SECTION_OUTSIDE_COLOR: [f32; 3] = [0.95, 0.45, 0.10];

/// [`SectionView`] as the raymarcher reads it.
#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct GpuSection {
    /// Points to the side that is cut away.
    normal: Vec3,
    /// 1 when the section is shown.
    enabled: u32,
    position: f32,
}

impl From<SectionView> for GpuSection {
    fn from(section: SectionView) -> Self {
        Self {
            normal: section.cut_normal(),
            enabled: section.enabled.into(),
            position: section.position.clamp(0.0, 1.0),
        }
    }
}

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

use bevy::{camera::primitives::Aabb, prelude::*, render::render_resource::ShaderType};

/// An axis-aligned box passed to shaders as `Box3` (see `assets/shaders/common_types.wgsl`).
#[derive(Clone, Copy, Debug, ShaderType)]
pub struct GpuBox3 {
    pub min: Vec3,
    pub max: Vec3,
}

impl From<Aabb> for GpuBox3 {
    fn from(value: Aabb) -> Self {
        Self {
            min: value.min().into(),
            max: value.max().into(),
        }
    }
}

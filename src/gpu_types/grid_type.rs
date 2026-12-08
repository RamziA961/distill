use bevy::{prelude::*, render::render_resource::ShaderType};
use distill_core::SdfGrid;

/// An [`SdfGrid`] passed to shaders as `SdfGrid` (see `assets/shaders/common_types.wgsl`).
#[derive(Clone, Copy, Debug, ShaderType)]
pub struct GpuSdfGrid {
    pub min: Vec3,
    pub voxel_size: f32,
    pub resolution: u32,
}

impl From<SdfGrid> for GpuSdfGrid {
    fn from(grid: SdfGrid) -> Self {
        Self {
            min: grid.min,
            voxel_size: grid.voxel_size,
            resolution: grid.resolution,
        }
    }
}

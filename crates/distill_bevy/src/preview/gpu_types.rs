//! The types that the preview's shaders read, with the same layout as in the WESL code.

use bevy::{prelude::*, render::render_resource::ShaderType};
use distill_core::SdfGrid;

/// An [`SdfGrid`], in the form that shaders read it: `SdfGrid` in distill_script's
/// `common_types.wesl`.
#[derive(Clone, Copy, Debug, PartialEq, ShaderType)]
pub struct GpuSdfGrid {
    pub min: Vec3,
    pub voxel_size: f32,
    pub resolution: UVec3,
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

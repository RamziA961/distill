//! How a field's values are stored on the GPU: the texels of its bricks, and its grid as
//! shaders read it.

use bytemuck::{Pod, Zeroable};
use distill_core::SdfGrid;

/// Whether a texel is a whole float rather than a half: only in a browser, where wgpu cannot
/// ask to write half floats from shaders. It takes twice the memory, for values the shaders
/// round to a half float's either way. The shaders' `whole_floats`.
pub(crate) const WHOLE_FLOATS: bool = cfg!(target_family = "wasm");

/// Texel format of SDF textures: one float per voxel, half or whole ([`WHOLE_FLOATS`]),
/// holding the field in voxels rather than model units (see [`sdf_texels`]). Shaders write it
/// as a storage texture and sample it, which needs [`SDF_FEATURE`].
pub const SDF_FORMAT: wgpu::TextureFormat = if WHOLE_FLOATS {
    wgpu::TextureFormat::R32Float
} else {
    wgpu::TextureFormat::R16Float
};

/// What a device needs for shaders to write and sample [`SDF_FORMAT`].
pub const SDF_FEATURE: wgpu::Features = if WHOLE_FLOATS {
    wgpu::Features::FLOAT32_FILTERABLE
} else {
    wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
};

/// Why a GPU cannot hold SDF textures: shaders could not write or sample them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SdfFormatError {
    #[error("the device lacks {SDF_FEATURE:?}, which using {SDF_FORMAT:?} textures needs")]
    MissingFeature,
    #[error("this GPU cannot write {SDF_FORMAT:?} textures from shaders")]
    Unsupported,
}

/// Whether `device`, from `adapter`, can write [`SDF_FORMAT`] textures from shaders and
/// sample them, as voxelizing, running scripts and the preview do. Without it, building their
/// pipelines fails.
pub fn check_sdf_format(
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
) -> Result<(), SdfFormatError> {
    if !device.features().contains(SDF_FEATURE) {
        return Err(SdfFormatError::MissingFeature);
    }
    let features = adapter.get_texture_format_features(SDF_FORMAT);
    if !features
        .allowed_usages
        .contains(wgpu::TextureUsages::STORAGE_BINDING)
        || !features
            .flags
            .contains(wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY)
    {
        return Err(SdfFormatError::Unsupported);
    }
    Ok(())
}

/// Bytes of one texel of [`SDF_FORMAT`].
pub const SDF_TEXEL_BYTES: u32 = if WHOLE_FLOATS { 4 } else { 2 };

/// The texels of an SDF texture for `grid` holding `values`, in model units: each value in
/// voxels, rounded to a half float. A half float is finest near zero, where the surface is:
/// it rounds a value by at most 1/2048 of itself. In voxels, its range (65504) holds any
/// grid's distances, and its finest values any surface's, whatever the mesh's units.
/// Mirrors `sdf_to_texel` in `common_types.wesl`.
pub fn sdf_texels(grid: &SdfGrid, values: &[f32]) -> Vec<u8> {
    let halves = (values.iter()).map(|&value| half::f16::from_f32(value / grid.voxel_size));
    if WHOLE_FLOATS {
        halves
            .flat_map(|half| half.to_f32().to_le_bytes())
            .collect()
    } else {
        halves.flat_map(|half| half.to_le_bytes()).collect()
    }
}

/// The values, in model units, that texels of an SDF texture for `grid` hold: the reverse
/// of [`sdf_texels`].
pub(crate) fn sdf_values(grid: &SdfGrid, texels: &[u8], values: &mut Vec<f32>) {
    if WHOLE_FLOATS {
        let (texels, _) = texels.as_chunks::<4>();
        let floats = texels.iter().map(|&bytes| f32::from_le_bytes(bytes));
        values.extend(floats.map(|value| value * grid.voxel_size));
    } else {
        let (texels, _) = texels.as_chunks::<2>();
        let halves = texels.iter().map(|&bytes| half::f16::from_le_bytes(bytes));
        values.extend(halves.map(|half| half.to_f32() * grid.voxel_size));
    }
}

/// `SdfGrid` in the layout of `SdfGrid` in `common_types.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuSdfGrid {
    min: [f32; 3],
    voxel_size: f32,
    resolution: [u32; 3],
    _pad: u32,
}

impl From<&SdfGrid> for GpuSdfGrid {
    fn from(grid: &SdfGrid) -> Self {
        Self {
            min: grid.min.to_array(),
            voxel_size: grid.voxel_size,
            resolution: grid.resolution.to_array(),
            _pad: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use naga::{StorageFormat, TypeInner};

    use super::*;
    use crate::shaders::{self, STEP, VOXELIZE};

    /// Half floats hold a field in half the memory; whole ones are for browsers alone.
    #[test]
    fn a_desktop_holds_fields_as_half_floats() {
        assert_eq!(SDF_FORMAT, wgpu::TextureFormat::R16Float);
        assert_eq!(SDF_TEXEL_BYTES, 2);
        for file in [VOXELIZE, STEP] {
            let module = shaders::compile(file)
                .unwrap_or_else(|e| panic!("{e}"))
                .module;
            let written: Vec<_> = (module.types.iter())
                .filter_map(|(_, ty)| match ty.inner {
                    TypeInner::Image {
                        class: naga::ImageClass::Storage { format, .. },
                        ..
                    } => Some(format),
                    _ => None,
                })
                .collect();
            assert_eq!(written, [StorageFormat::R16Float], "{}", file.name);
        }
    }
}

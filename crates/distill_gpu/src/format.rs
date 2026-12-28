//! How a field's values are stored on the GPU: the texels of its bricks, and its grid as shaders
//! read it.

use bytemuck::{Pod, Zeroable};
use distill_core::SdfGrid;

/// Whether texels are whole floats instead of half floats. This is only the case in a browser,
/// where wgpu has no way to ask for writing half floats from shaders. It takes twice the memory,
/// but gives the same values, as the shaders round them to half floats either way. Shaders call
/// this `whole_floats`.
pub(crate) const WHOLE_FLOATS: bool = cfg!(target_family = "wasm");

/// The texel format of SDF textures: one half or whole float for each voxel (see
/// `WHOLE_FLOATS`). The field is stored in voxels, not in model units (see [`sdf_texels`]).
/// Shaders both write it as a storage texture and sample it, which requires [`SDF_FEATURE`].
pub const SDF_FORMAT: wgpu::TextureFormat = if WHOLE_FLOATS {
    wgpu::TextureFormat::R32Float
} else {
    wgpu::TextureFormat::R16Float
};

/// What to ask a GPU for when creating a device, so that it can hold fields. Without it, shaders
/// cannot write and sample the textures that have the bricks.
pub const SDF_FEATURE: wgpu::Features = if WHOLE_FLOATS {
    wgpu::Features::FLOAT32_FILTERABLE
} else {
    wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
};

/// Why a GPU cannot hold fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SdfFormatError {
    /// The feature was not asked for when the device was made, or the GPU does not have it.
    #[error("the device lacks {SDF_FEATURE:?}, which using {SDF_FORMAT:?} textures needs")]
    MissingFeature,
    /// The GPU has the feature, but cannot use it for the textures of bricks.
    #[error("this GPU cannot write {SDF_FORMAT:?} textures from shaders")]
    Unsupported,
}

/// Checks whether a GPU can hold fields. Call this before anything else in this crate, because
/// nothing in it works without. `device` must come from `adapter`.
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

/// The number of bytes in a texel of [`SDF_FORMAT`].
pub const SDF_TEXEL_BYTES: u32 = if WHOLE_FLOATS { 4 } else { 2 };

/// Turns `values`, in model units, into the texels of an SDF texture for `grid`. Each value is
/// converted to voxels and rounded to a half float. This mirrors `sdf_to_texel` in
/// `common_types.wesl`.
///
/// Half floats are most precise near zero, which is where the surface is: rounding changes a
/// value by at most 1/2048 of itself. Because the values are in voxels, they fit whatever the
/// mesh's units are. The range of a half float (up to 65504) covers the distances of any grid,
/// and its smallest steps are fine enough for any surface.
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

/// The values, in model units, that the texels of an SDF texture for `grid` hold. This is the
/// reverse of [`sdf_texels`].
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

/// An `SdfGrid`, laid out like `SdfGrid` in `common_types.wesl`.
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

    /// Half floats take half the memory, so whole ones should only be used in browsers.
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

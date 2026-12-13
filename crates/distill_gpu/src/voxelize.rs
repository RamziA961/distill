//! Mesh to SDF on the GPU.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use distill_core::{Bvh, SdfGrid};
use wgpu::util::DeviceExt;

use crate::{
    PassTimer,
    shaders::{self, ShaderError},
};

/// Texel format of SDF textures: one half float per voxel, holding the field in voxels
/// rather than model units (see [`sdf_texels`]). Shaders write it as a storage texture,
/// which needs [`wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`].
pub const SDF_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;

/// Why a GPU cannot hold SDF textures: shaders could not write them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SdfFormatError {
    #[error(
        "the device lacks TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES, which writing {SDF_FORMAT:?} \
         textures from shaders needs"
    )]
    MissingFeature,
    #[error("this GPU cannot write {SDF_FORMAT:?} textures from shaders")]
    Unsupported,
}

/// Whether `device`, from `adapter`, can write [`SDF_FORMAT`] textures from shaders, as
/// voxelizing and running scripts do. Without it, building their pipelines fails.
pub fn check_sdf_format(
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
) -> Result<(), SdfFormatError> {
    if !device
        .features()
        .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
    {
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
pub const SDF_TEXEL_BYTES: u32 = 2;

/// The texels of an SDF texture for `grid` holding `values`, in model units: each value in
/// voxels, as a half float. A half float is finest near zero, where the surface is: it
/// rounds a value by at most 1/2048 of itself. In voxels, its range (65504) holds any
/// grid's distances, and its finest values any surface's, whatever the mesh's units.
/// Mirrors `sdf_to_texel` in `common_types.wesl`.
pub fn sdf_texels(grid: &SdfGrid, values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|&value| half::f16::from_f32(value / grid.voxel_size).to_le_bytes())
        .collect()
}

/// The values, in model units, that texels of an SDF texture for `grid` hold: the reverse
/// of [`sdf_texels`].
pub(crate) fn sdf_values(grid: &SdfGrid, texels: &[u8], values: &mut Vec<f32>) {
    let (texels, _) = texels.as_chunks::<2>();
    values.extend(
        texels
            .iter()
            .map(|&bytes| half::f16::from_le_bytes(bytes).to_f32() * grid.voxel_size),
    );
}

/// Must match `@workgroup_size` in `voxelize.wesl`.
const WORKGROUP_SIZE: u32 = 4;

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

/// A texture the voxelizer can write and shaders can sample, holding one texel per voxel
/// of `grid`.
pub fn sdf_texture_descriptor(grid: &SdfGrid) -> wgpu::TextureDescriptor<'static> {
    wgpu::TextureDescriptor {
        label: Some("distill sdf"),
        size: wgpu::Extent3d {
            width: grid.resolution.x,
            height: grid.resolution.y,
            depth_or_array_layers: grid.resolution.z,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: SDF_FORMAT,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    }
}

/// Samples the signed distance to a mesh at every voxel of a grid.
pub struct Voxelizer {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    slab_layout: wgpu::BindGroupLayout,
}

/// A mesh and a grid's texture made ready to voxelize, a slab of layers at a time.
pub struct Voxelization {
    bind_group: wgpu::BindGroup,
    grid: SdfGrid,
}

/// A part of a grid to voxelize: rows, along y, of layers, along z, each row whole along x.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slab {
    pub rows: Range<u32>,
    pub layers: Range<u32>,
}

impl Slab {
    /// Every voxel of `grid`.
    pub fn whole(grid: &SdfGrid) -> Self {
        Self {
            rows: 0..grid.resolution.y,
            layers: 0..grid.resolution.z,
        }
    }
}

/// `Slab` in `voxelize.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuSlab {
    first_row: u32,
    end_row: u32,
    first_layer: u32,
    end_layer: u32,
}

impl Voxelizer {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        let module = shaders::compile(shaders::VOXELIZE)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("distill voxelize"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        });

        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distill voxelize"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: SDF_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D3,
                    },
                    count: None,
                },
                storage(1),
                storage(2),
                storage(4),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let slab_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distill voxelize slab"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("distill voxelize"),
            bind_group_layouts: &[Some(&layout), Some(&slab_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("distill voxelize"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });

        Ok(Self {
            pipeline,
            layout,
            slab_layout,
        })
    }

    /// Records a pass that fills `target` with the signed distance to `bvh`'s mesh at every
    /// voxel of `grid`, in one dispatch; see [`Self::prepare`] to spread it over several.
    pub fn voxelize(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        bvh: &Bvh,
        grid: &SdfGrid,
        target: &wgpu::TextureView,
    ) {
        let voxelization = self.prepare(device, bvh, grid, target);
        self.record(device, encoder, &voxelization, &Slab::whole(grid), None);
    }

    /// Uploads `bvh`'s mesh to voxelize into `target`, which must view a texture made from
    /// [`sdf_texture_descriptor`] for `grid`. Its buffers are freed once the
    /// [`Voxelization`] is dropped and the work recorded from it is done.
    pub fn prepare(
        &self,
        device: &wgpu::Device,
        bvh: &Bvh,
        grid: &SdfGrid,
        target: &wgpu::TextureView,
    ) -> Voxelization {
        let buffer = |label, contents: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        let triangles = buffer(
            "distill triangles",
            bytemuck::cast_slice(&bvh.gpu_triangles()),
            wgpu::BufferUsages::STORAGE,
        );
        let nodes = buffer(
            "distill bvh nodes",
            bytemuck::cast_slice(bvh.nodes()),
            wgpu::BufferUsages::STORAGE,
        );
        let dipoles = buffer(
            "distill bvh dipoles",
            bytemuck::cast_slice(bvh.dipoles()),
            wgpu::BufferUsages::STORAGE,
        );
        let uniform = buffer(
            "distill grid",
            bytemuck::bytes_of(&GpuSdfGrid::from(grid)),
            wgpu::BufferUsages::UNIFORM,
        );

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill voxelize"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(target),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: triangles.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: nodes.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: dipoles.as_entire_binding(),
                },
            ],
        });

        Voxelization {
            bind_group,
            grid: *grid,
        }
    }

    /// Records a pass that fills `slab` of `voxelization`'s grid, timed by `timer` if given.
    pub fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
        slab: &Slab,
        timer: Option<&PassTimer>,
    ) {
        let resolution = voxelization.grid.resolution;
        let rows = slab.rows.start..slab.rows.end.min(resolution.y);
        let layers = slab.layers.start..slab.layers.end.min(resolution.z);
        if rows.is_empty() || layers.is_empty() {
            return;
        }
        let slab = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("distill voxelize slab"),
            contents: bytemuck::bytes_of(&GpuSlab {
                first_row: rows.start,
                end_row: rows.end,
                first_layer: layers.start,
                end_layer: layers.end,
            }),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let slab = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill voxelize slab"),
            layout: &self.slab_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: slab.as_entire_binding(),
            }],
        });

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize"),
            timestamp_writes: timer.map(PassTimer::writes),
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &voxelization.bind_group, &[]);
        pass.set_bind_group(1, &slab, &[]);
        pass.dispatch_workgroups(
            resolution.x.div_ceil(WORKGROUP_SIZE),
            rows.len().div_ceil(WORKGROUP_SIZE as usize) as u32,
            layers.len().div_ceil(WORKGROUP_SIZE as usize) as u32,
        );
        drop(pass);
        if let Some(timer) = timer {
            timer.resolve(encoder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaders::tests::binding_size;

    #[test]
    fn kernel_validates_and_matches_uploaded_layouts() {
        let module = shaders::compile(shaders::VOXELIZE).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            binding_size(&module, "triangles") as usize,
            size_of::<distill_core::GpuTriangle>()
        );
        assert_eq!(
            binding_size(&module, "bvh_nodes") as usize,
            size_of::<distill_core::GpuBvhNode>()
        );
        assert_eq!(
            binding_size(&module, "grid") as usize,
            size_of::<GpuSdfGrid>()
        );
        assert_eq!(
            binding_size(&module, "dipoles") as usize,
            size_of::<distill_core::GpuDipole>()
        );
        assert_eq!(binding_size(&module, "slab") as usize, size_of::<GpuSlab>());
    }
}

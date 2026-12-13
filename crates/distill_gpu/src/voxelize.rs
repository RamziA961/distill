//! Mesh to SDF on the GPU.

use std::{ops::Range, sync::Arc};

use bytemuck::{Pod, Zeroable};
use distill_core::{BRICK, Bvh, SdfGrid};
use wgpu::util::DeviceExt;

use crate::{
    PassTimer, ReadbackError,
    readback::WordProbe,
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

/// Must match the `@workgroup_size` of `voxelize.wesl`'s passes over cells and voxels.
const WORKGROUP_SIZE: u32 = 4;

/// Values a brick holds along each side: its own [`BRICK`]³ voxels and the next cell's
/// first layer. Must match `SIDE` in `voxelize.wesl`.
pub const BRICK_SIDE: u32 = BRICK + 1;

/// Voxels sampled for each brick.
pub const BRICK_VOXELS: u32 = BRICK_SIDE * BRICK_SIDE * BRICK_SIDE;

/// The most workgroups a dispatch has along an axis, as WebGPU's default limits allow.
const MAX_WORKGROUPS: u32 = 65535;

/// Samples the signed distance to a mesh into a sparse field, a coarse grid with bricks of
/// fine voxels near the surface, and writes it out dense. See `voxelize.wesl`, and
/// `distill_core::SparseField`, which reads the same field on the CPU.
pub struct Voxelizer {
    coarse: wgpu::ComputePipeline,
    choose: wgpu::ComputePipeline,
    bricks: wgpu::ComputePipeline,
    densify: wgpu::ComputePipeline,
    mesh_layout: wgpu::BindGroupLayout,
    cells_layout: wgpu::BindGroupLayout,
    bricks_layout: wgpu::BindGroupLayout,
    densify_layout: wgpu::BindGroupLayout,
}

/// A mesh and a grid made ready to voxelize: its cells first, then, once their bricks are
/// counted and given a pool, the bricks a slab at a time, then the dense texture.
pub struct Voxelization {
    grid: SdfGrid,
    target: wgpu::TextureView,
    mesh: wgpu::BindGroup,
    cells: wgpu::BindGroup,
    /// How many bricks were given out, and its way back.
    count_buffer: wgpu::Buffer,
    count: Arc<WordProbe>,
    /// The bricks' pool, once they are counted.
    pool: Option<Pool>,
}

struct Pool {
    count: u32,
    /// Bricks along x and y of the pool.
    atlas: [u32; 2],
    texture: wgpu::Texture,
}

/// How many bricks a grid's cells were given, on its way back from the GPU.
#[derive(Clone)]
pub struct BrickCount(Arc<WordProbe>);

impl BrickCount {
    /// Starts reading the count back, once the encoder that chose the bricks is submitted.
    pub fn start(&self) {
        self.0.start();
    }

    /// The count, once it is back, without waiting.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<u32, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| words[0]))
    }

    /// Waits for the count. For tests and tools that block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<u32, ReadbackError> {
        self.0.wait(device).map(|words| words[0])
    }
}

/// `Bricks` in `voxelize.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuBricks {
    first: u32,
    end: u32,
    atlas: [u32; 2],
}

/// The most bricks along each side of the pool: a 3D texture of 2048 texels a side, the
/// most every GPU wgpu supports.
const MOST_ATLAS_BRICKS: u32 = 2048 / BRICK_SIDE;

/// Why bricks could not be given a pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0} bricks are more than a pool of 2048³ texels holds")]
pub struct TooManyBricks(pub u32);

impl Voxelizer {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        let module = shaders::compile(shaders::VOXELIZE)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("distill voxelize"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let storage = |binding, read_only| {
            entry(
                binding,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )
        };
        let uniform = |binding| {
            entry(
                binding,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )
        };
        let written = |binding| {
            entry(
                binding,
                wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: SDF_FORMAT,
                    view_dimension: wgpu::TextureViewDimension::D3,
                },
            )
        };
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let mesh_layout = layout(
            "distill voxelize mesh",
            &[storage(0, true), storage(1, true), storage(2, true)],
        );
        let cells_layout = layout(
            "distill voxelize cells",
            &[
                uniform(0),
                storage(1, false),
                storage(2, false),
                storage(3, false),
                storage(4, false),
            ],
        );
        let bricks_layout = layout("distill voxelize bricks", &[uniform(0), written(1)]);
        let densify_layout = layout(
            "distill voxelize densify",
            &[
                uniform(0),
                entry(
                    2,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                ),
                written(3),
            ],
        );
        let pipeline = |entry_point, third: Option<&wgpu::BindGroupLayout>| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry_point),
                bind_group_layouts: &[Some(&mesh_layout), Some(&cells_layout), third],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Ok(Self {
            coarse: pipeline("sample_coarse", None),
            choose: pipeline("choose", None),
            bricks: pipeline("sample_bricks", Some(&bricks_layout)),
            densify: pipeline("densify", Some(&densify_layout)),
            mesh_layout,
            cells_layout,
            bricks_layout,
            densify_layout,
        })
    }

    /// Fills `target` with the signed distance to `bvh`'s mesh at every voxel of `grid`,
    /// waiting for the GPU to count the bricks between the passes. For tests and tools that
    /// block; see [`Self::prepare`] to spread the work over frames.
    pub fn voxelize(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bvh: &Bvh,
        grid: &SdfGrid,
        target: &wgpu::TextureView,
    ) -> Result<u32, VoxelizeError> {
        let mut voxelization = self.prepare(device, bvh, grid, target);
        let mut encoder = device.create_command_encoder(&Default::default());
        let count = self.record_cells(&mut encoder, &voxelization);
        queue.submit([encoder.finish()]);
        count.start();
        let count = count.wait(device)?;
        self.give_pool(device, &mut voxelization, count)?;
        let mut encoder = device.create_command_encoder(&Default::default());
        self.record_bricks(device, &mut encoder, &voxelization, 0..count, None);
        self.record_densify(device, &mut encoder, &voxelization);
        queue.submit([encoder.finish()]);
        Ok(count)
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
        let storage = wgpu::BufferUsages::STORAGE;
        let triangles = buffer(
            "distill triangles",
            bytemuck::cast_slice(&bvh.gpu_triangles()),
            storage,
        );
        let nodes = buffer(
            "distill bvh nodes",
            bytemuck::cast_slice(bvh.nodes()),
            storage,
        );
        let dipoles = buffer(
            "distill bvh dipoles",
            bytemuck::cast_slice(bvh.dipoles()),
            storage,
        );
        let uniform = buffer(
            "distill grid",
            bytemuck::bytes_of(&GpuSdfGrid::from(grid)),
            wgpu::BufferUsages::UNIFORM,
        );
        let cells = cell_count(grid);
        let words = |label, count: u64| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: count.max(1) * 4,
                usage: storage,
                mapped_at_creation: false,
            })
        };
        let corners = (self::cells(grid) + 1).as_u64vec3().element_product();
        let coarse = words("distill coarse", corners);
        let table = words("distill brick table", cells);
        let brick_cells = words("distill brick cells", cells);
        let count = buffer(
            "distill brick count",
            &[0; 4],
            storage | wgpu::BufferUsages::COPY_SRC,
        );
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill brick count readback"),
            size: 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = |label, layout, buffers: &[&wgpu::Buffer]| {
            let entries: Vec<_> = buffers
                .iter()
                .enumerate()
                .map(|(binding, buffer)| wgpu::BindGroupEntry {
                    binding: binding as u32,
                    resource: buffer.as_entire_binding(),
                })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &entries,
            })
        };
        let mesh = bind(
            "distill voxelize mesh",
            &self.mesh_layout,
            &[&triangles, &nodes, &dipoles],
        );
        let cells = bind(
            "distill voxelize cells",
            &self.cells_layout,
            &[&uniform, &coarse, &table, &brick_cells, &count],
        );
        Voxelization {
            grid: *grid,
            target: target.clone(),
            mesh,
            cells,
            count_buffer: count,
            count: Arc::new(WordProbe::new(readback)),
            pool: None,
        }
    }
}

/// Why a blocking [`Voxelizer::voxelize`] failed.
#[derive(Debug, thiserror::Error)]
pub enum VoxelizeError {
    #[error("cannot read the bricks' count back: {0}")]
    Count(#[from] ReadbackError),
    #[error(transparent)]
    TooManyBricks(#[from] TooManyBricks),
}

/// How many cells of [`BRICK`]³ voxels `grid` is cut into.
fn cell_count(grid: &SdfGrid) -> u64 {
    cells(grid).as_u64vec3().element_product()
}

fn cells(grid: &SdfGrid) -> glam::UVec3 {
    (grid.resolution + BRICK - 1) / BRICK
}

impl Voxelizer {
    /// Records the passes over `voxelization`'s cells: sampling the coarse grid and giving
    /// bricks to the cells near the surface. Once the encoder is submitted, start reading
    /// the count it returns; [`Self::give_pool`] then needs it.
    pub fn record_cells(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
    ) -> BrickCount {
        let n = cells(&voxelization.grid);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize cells"),
            timestamp_writes: None,
        });
        // The cells' corners, then the cells.
        for (pipeline, n) in [(&self.coarse, n + 1), (&self.choose, n)] {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &voxelization.mesh, &[]);
            pass.set_bind_group(1, &voxelization.cells, &[]);
            pass.dispatch_workgroups(
                n.x.div_ceil(WORKGROUP_SIZE),
                n.y.div_ceil(WORKGROUP_SIZE),
                n.z.div_ceil(WORKGROUP_SIZE),
            );
        }
        drop(pass);
        encoder.copy_buffer_to_buffer(
            &voxelization.count_buffer,
            0,
            voxelization.count.buffer(),
            0,
            4,
        );
        BrickCount(voxelization.count.clone())
    }

    /// Makes `voxelization` a pool for its `count` bricks, as [`BrickCount`] read it.
    pub fn give_pool(
        &self,
        device: &wgpu::Device,
        voxelization: &mut Voxelization,
        count: u32,
    ) -> Result<(), TooManyBricks> {
        let across = count.clamp(1, MOST_ATLAS_BRICKS);
        let down = count.div_ceil(across).clamp(1, MOST_ATLAS_BRICKS);
        let deep = count.div_ceil(across * down).max(1);
        if deep > MOST_ATLAS_BRICKS {
            return Err(TooManyBricks(count));
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("distill brick pool"),
            size: wgpu::Extent3d {
                width: across * BRICK_SIDE,
                height: down * BRICK_SIDE,
                depth_or_array_layers: deep * BRICK_SIDE,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: SDF_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        voxelization.pool = Some(Pool {
            count,
            atlas: [across, down],
            texture,
        });
        Ok(())
    }

    /// The uniform saying which `bricks` of `pool` a pass reaches.
    fn bricks_uniform(device: &wgpu::Device, pool: &Pool, bricks: Range<u32>) -> wgpu::Buffer {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("distill voxelize bricks"),
            contents: bytemuck::bytes_of(&GpuBricks {
                first: bricks.start,
                end: bricks.end,
                atlas: pool.atlas,
            }),
            usage: wgpu::BufferUsages::UNIFORM,
        })
    }

    /// Records a pass sampling `bricks` of `voxelization`'s, given a pool, timed by `timer`
    /// if given.
    ///
    /// # Panics
    ///
    /// Without a pool from [`Self::give_pool`].
    pub fn record_bricks(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
        bricks: Range<u32>,
        timer: Option<&PassTimer>,
    ) {
        let pool = voxelization.pool.as_ref().expect("the bricks have a pool");
        let bricks = bricks.start..bricks.end.min(pool.count);
        if bricks.is_empty() {
            return;
        }
        let uniform = Self::bricks_uniform(device, pool, bricks.clone());
        let view = pool.texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill voxelize bricks"),
            layout: &self.bricks_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize bricks"),
            timestamp_writes: timer.map(PassTimer::writes),
        });
        pass.set_pipeline(&self.bricks);
        pass.set_bind_group(0, &voxelization.mesh, &[]);
        pass.set_bind_group(1, &voxelization.cells, &[]);
        pass.set_bind_group(2, &group, &[]);
        let count = bricks.len() as u32;
        pass.dispatch_workgroups(count.min(MAX_WORKGROUPS), count.div_ceil(MAX_WORKGROUPS), 1);
        drop(pass);
        if let Some(timer) = timer {
            timer.resolve(encoder);
        }
    }

    /// Records the pass writing `voxelization`'s target from its bricks, once they are all
    /// recorded, and from the coarse grid elsewhere.
    ///
    /// # Panics
    ///
    /// Without a pool from [`Self::give_pool`].
    pub fn record_densify(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
    ) {
        let pool = voxelization.pool.as_ref().expect("the bricks have a pool");
        let uniform = Self::bricks_uniform(device, pool, 0..pool.count);
        let view = pool.texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill voxelize densify"),
            layout: &self.densify_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&voxelization.target),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize densify"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.densify);
        pass.set_bind_group(0, &voxelization.mesh, &[]);
        pass.set_bind_group(1, &voxelization.cells, &[]);
        pass.set_bind_group(2, &group, &[]);
        let n = voxelization.grid.resolution;
        pass.dispatch_workgroups(
            n.x.div_ceil(WORKGROUP_SIZE),
            n.y.div_ceil(WORKGROUP_SIZE),
            n.z.div_ceil(WORKGROUP_SIZE),
        );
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
            binding_size(&module, "bricks") as usize,
            size_of::<GpuBricks>()
        );
        assert_eq!(
            binding_size(&module, "dipoles") as usize,
            size_of::<distill_core::GpuDipole>()
        );
    }
}

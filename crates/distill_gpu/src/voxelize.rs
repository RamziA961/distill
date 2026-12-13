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
    part_layout: wgpu::BindGroupLayout,
    bricks_layout: wgpu::BindGroupLayout,
    densify_layout: wgpu::BindGroupLayout,
}

/// A mesh and a grid made ready to voxelize, in parts that can be spread over frames: the
/// coarse grid's layers, then, once the cells near the surface are given bricks, counted
/// and given a pool, the bricks, then the dense texture's layers.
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
struct GpuPart {
    first: u32,
    end: u32,
    atlas: [u32; 2],
}

/// Why bricks could not be given a pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{count} bricks are more than this GPU's largest 3D texture, {side} texels a side, holds")]
pub struct TooManyBricks {
    pub count: u32,
    pub side: u32,
}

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
            &[
                storage(0, true),
                storage(1, true),
                storage(2, true),
                storage(3, true),
            ],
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
        let part_layout = layout("distill voxelize part", &[uniform(0)]);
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
            coarse: pipeline("sample_coarse", Some(&part_layout)),
            choose: pipeline("choose", None),
            bricks: pipeline("sample_bricks", Some(&bricks_layout)),
            densify: pipeline("densify", Some(&densify_layout)),
            mesh_layout,
            cells_layout,
            part_layout,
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
        self.record_coarse(device, &mut encoder, &voxelization, 0..u32::MAX, None);
        let count = self.record_choose(&mut encoder, &voxelization);
        queue.submit([encoder.finish()]);
        count.start();
        let count = count.wait(device)?;
        self.give_pool(device, &mut voxelization, count)?;
        let mut encoder = device.create_command_encoder(&Default::default());
        self.record_bricks(device, &mut encoder, &voxelization, 0..count, None);
        self.record_densify(device, &mut encoder, &voxelization, 0..u32::MAX, None);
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
        // A buffer is never empty: a piece of no length stands for no boundary.
        let none = [distill_core::GpuBoundary::zeroed()];
        let pieces = match bvh.boundary() {
            [] => &none[..],
            pieces => pieces,
        };
        let boundary = buffer(
            "distill mesh boundary",
            bytemuck::cast_slice(pieces),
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
        // A distance at each corner, and whether it rules out a seam about it.
        let coarse = words("distill coarse", 2 * corners);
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
            &[&triangles, &nodes, &dipoles, &boundary],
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
    /// Records a pass sampling `layers` of `voxelization`'s coarse grid, timed by `timer`
    /// if given: see [`Voxelization::coarse_layers`].
    pub fn record_coarse(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
        layers: Range<u32>,
        timer: Option<&PassTimer>,
    ) {
        let n = cells(&voxelization.grid) + 1;
        let layers = layers.start..layers.end.min(n.z);
        if layers.is_empty() {
            return;
        }
        let group = self.part_group(device, &self.part_layout, layers.clone(), [0, 0], &[]);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize coarse"),
            timestamp_writes: timer.map(PassTimer::writes),
        });
        pass.set_pipeline(&self.coarse);
        pass.set_bind_group(0, &voxelization.mesh, &[]);
        pass.set_bind_group(1, &voxelization.cells, &[]);
        pass.set_bind_group(2, &group, &[]);
        pass.dispatch_workgroups(
            n.x.div_ceil(WORKGROUP_SIZE),
            n.y.div_ceil(WORKGROUP_SIZE),
            (layers.len() as u32).div_ceil(WORKGROUP_SIZE),
        );
        drop(pass);
        if let Some(timer) = timer {
            timer.resolve(encoder);
        }
    }

    /// Records the pass giving bricks to the cells near the surface, once every layer of
    /// the coarse grid is recorded. Once the encoder is submitted, start reading the count
    /// it returns; [`Self::give_pool`] then needs it.
    pub fn record_choose(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
    ) -> BrickCount {
        let n = cells(&voxelization.grid);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize choose"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.choose);
        pass.set_bind_group(0, &voxelization.mesh, &[]);
        pass.set_bind_group(1, &voxelization.cells, &[]);
        pass.dispatch_workgroups(
            n.x.div_ceil(WORKGROUP_SIZE),
            n.y.div_ceil(WORKGROUP_SIZE),
            n.z.div_ceil(WORKGROUP_SIZE),
        );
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

    /// The bind group saying which `part` of the work a pass does, with `entries` after it.
    fn part_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        part: Range<u32>,
        atlas: [u32; 2],
        entries: &[wgpu::BindGroupEntry],
    ) -> wgpu::BindGroup {
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("distill voxelize part"),
            contents: bytemuck::bytes_of(&GpuPart {
                first: part.start,
                end: part.end,
                atlas,
            }),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let mut all = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        }];
        all.extend_from_slice(entries);
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill voxelize part"),
            layout,
            entries: &all,
        })
    }

    /// The most bricks a pool on `device` holds: as many as its largest 3D texture does.
    pub fn most_bricks(device: &wgpu::Device) -> u32 {
        let most = device.limits().max_texture_dimension_3d / BRICK_SIDE;
        most.saturating_mul(most).saturating_mul(most)
    }

    /// Makes `voxelization` a pool for its `count` bricks, as [`BrickCount`] read it.
    pub fn give_pool(
        &self,
        device: &wgpu::Device,
        voxelization: &mut Voxelization,
        count: u32,
    ) -> Result<(), TooManyBricks> {
        let side = device.limits().max_texture_dimension_3d;
        let most = side / BRICK_SIDE;
        if count > Self::most_bricks(device) {
            return Err(TooManyBricks { count, side });
        }
        let across = count.clamp(1, most.max(1));
        let down = count.div_ceil(across).clamp(1, most.max(1));
        let deep = count.div_ceil(across * down).max(1);
        if deep > most {
            return Err(TooManyBricks { count, side });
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
        let view = pool.texture.create_view(&Default::default());
        let group = self.part_group(
            device,
            &self.bricks_layout,
            bricks.clone(),
            pool.atlas,
            &[wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        );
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

    /// Records a pass writing `layers` of `voxelization`'s target, along z, from its bricks,
    /// once they are all recorded, and from the coarse grid elsewhere; timed by `timer` if
    /// given.
    ///
    /// # Panics
    ///
    /// Without a pool from [`Self::give_pool`].
    pub fn record_densify(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
        layers: Range<u32>,
        timer: Option<&PassTimer>,
    ) {
        let pool = voxelization.pool.as_ref().expect("the bricks have a pool");
        let n = voxelization.grid.resolution;
        let layers = layers.start..layers.end.min(n.z);
        if layers.is_empty() {
            return;
        }
        let view = pool.texture.create_view(&Default::default());
        let group = self.part_group(
            device,
            &self.densify_layout,
            layers.clone(),
            pool.atlas,
            &[
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&voxelization.target),
                },
            ],
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize densify"),
            timestamp_writes: timer.map(PassTimer::writes),
        });
        pass.set_pipeline(&self.densify);
        pass.set_bind_group(0, &voxelization.mesh, &[]);
        pass.set_bind_group(1, &voxelization.cells, &[]);
        pass.set_bind_group(2, &group, &[]);
        pass.dispatch_workgroups(
            n.x.div_ceil(WORKGROUP_SIZE),
            n.y.div_ceil(WORKGROUP_SIZE),
            (layers.len() as u32).div_ceil(WORKGROUP_SIZE),
        );
        drop(pass);
        if let Some(timer) = timer {
            timer.resolve(encoder);
        }
    }
}

impl Voxelization {
    /// The coarse grid's layers along z, and its points in each: what
    /// [`Voxelizer::record_coarse`] samples a part of.
    pub fn coarse_layers(&self) -> (u32, u64) {
        let n = cells(&self.grid) + 1;
        (n.z, u64::from(n.x) * u64::from(n.y))
    }

    /// The grid's layers of voxels along z, and its voxels in each: what
    /// [`Voxelizer::record_densify`] writes a part of.
    pub fn layers(&self) -> (u32, u64) {
        let n = self.grid.resolution;
        (n.z, u64::from(n.x) * u64::from(n.y))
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
        assert_eq!(binding_size(&module, "part") as usize, size_of::<GpuPart>());
        assert_eq!(
            binding_size(&module, "dipoles") as usize,
            size_of::<distill_core::GpuDipole>()
        );
        assert_eq!(
            binding_size(&module, "boundary") as usize,
            size_of::<distill_core::GpuBoundary>()
        );
    }
}

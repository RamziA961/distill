//! Mesh to SDF on the GPU.

use std::{ops::Range, sync::Arc};

use bytemuck::{Pod, Zeroable};
use distill_core::{Bvh, SdfGrid};
use wgpu::util::DeviceExt;

use crate::{
    PassTimer, ReadbackError,
    readback::WordProbe,
    shaders::{self, ShaderError},
    sparse::{self, BrickCount, Demand, SparseSdf, TooManyBricks},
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

/// Must match the `@workgroup_size` of `voxelize.wesl`'s passes over cells and corners.
const WORKGROUP_SIZE: u32 = 4;

/// The most workgroups a dispatch has along an axis, as WebGPU's default limits allow.
const MAX_WORKGROUPS: u32 = 65535;

/// Samples the signed distance to a mesh into a [`SparseSdf`]: see `voxelize.wesl`.
pub struct Voxelizer {
    coarse: wgpu::ComputePipeline,
    choose: wgpu::ComputePipeline,
    bricks: wgpu::ComputePipeline,
    extend: wgpu::ComputePipeline,
    copy: wgpu::ComputePipeline,
    extend_layout: wgpu::BindGroupLayout,
    copy_layout: wgpu::BindGroupLayout,
    mesh_layout: wgpu::BindGroupLayout,
    corners_layout: wgpu::BindGroupLayout,
    grid_layout: wgpu::BindGroupLayout,
    cells_layout: wgpu::BindGroupLayout,
    brick_cells_layout: wgpu::BindGroupLayout,
    part_layout: wgpu::BindGroupLayout,
    bricks_layout: wgpu::BindGroupLayout,
}

/// A mesh made ready to voxelize into a field of its own, in parts that can be spread over
/// frames: the coarse grid's layers, then, once the cells near the surface are given
/// bricks, counted and given a pool, the bricks.
pub struct Voxelization {
    field: SparseSdf,
    mesh: wgpu::BindGroup,
    /// The grid, the coarse grid and which corners fix the sign, for `sample_coarse` and
    /// `choose`; the grid alone, for `sample_bricks`.
    corners: wgpu::BindGroup,
    grid: wgpu::BindGroup,
    /// The table, the bricks' cells and their count, for `choose`; the bricks' cells alone,
    /// for `sample_bricks`.
    cells: wgpu::BindGroup,
    brick_cells: wgpu::BindGroup,
    /// How many bricks were given out, on its way back.
    count: Arc<WordProbe>,
    /// Bricks in the pool, once it is given one.
    bricks: Option<u32>,
    /// The field this one extends, whose bricks keep their slots, if it does.
    base: Option<Base>,
}

/// A field a [`Voxelization`] extends with more bricks: its bricks, and the group `extend`
/// reads its table and the demand on it through.
struct Base {
    field: Arc<SparseSdf>,
    bricks: u32,
    cells: wgpu::BindGroup,
}

/// `Part` in `voxelize.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuPart {
    first: u32,
    end: u32,
}

/// Why a blocking [`Voxelizer::voxelize`] failed.
#[derive(Debug, thiserror::Error)]
pub enum VoxelizeError {
    #[error("cannot read the bricks' count back: {0}")]
    Count(#[from] ReadbackError),
    #[error(transparent)]
    TooManyBricks(#[from] TooManyBricks),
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
        let corners_layout = layout(
            "distill voxelize corners",
            &[uniform(0), storage(1, false), storage(2, false)],
        );
        let grid_layout = layout("distill voxelize grid", &[uniform(0)]);
        let cells_layout = layout(
            "distill voxelize cells",
            &[storage(0, false), storage(1, false), storage(2, false)],
        );
        let brick_cells_layout = layout("distill voxelize brick cells", &[storage(1, false)]);
        let extend_layout = layout(
            "distill voxelize extend",
            &[
                storage(0, false),
                storage(1, false),
                storage(2, false),
                storage(3, true),
                storage(4, true),
            ],
        );
        let copy_layout = layout(
            "distill voxelize copy",
            &[entry(
                5,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D3,
                    multisampled: false,
                },
            )],
        );
        let part_layout = layout("distill voxelize part", &[uniform(0)]);
        let bricks_layout = layout(
            "distill voxelize bricks",
            &[
                uniform(0),
                entry(
                    1,
                    wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: SDF_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D3,
                    },
                ),
            ],
        );
        let pipeline = |entry_point, groups: &[Option<&wgpu::BindGroupLayout>]| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(entry_point),
                bind_group_layouts: groups,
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
            coarse: pipeline(
                "sample_coarse",
                &[
                    Some(&mesh_layout),
                    Some(&corners_layout),
                    None,
                    Some(&part_layout),
                ],
            ),
            choose: pipeline(
                "choose",
                &[None, Some(&corners_layout), Some(&cells_layout)],
            ),
            bricks: pipeline(
                "sample_bricks",
                &[
                    Some(&mesh_layout),
                    Some(&grid_layout),
                    Some(&brick_cells_layout),
                    Some(&bricks_layout),
                ],
            ),
            extend: pipeline("extend", &[None, Some(&grid_layout), Some(&extend_layout)]),
            copy: pipeline(
                "copy_bricks",
                &[None, None, Some(&copy_layout), Some(&bricks_layout)],
            ),
            extend_layout,
            copy_layout,
            mesh_layout,
            corners_layout,
            grid_layout,
            cells_layout,
            brick_cells_layout,
            part_layout,
            bricks_layout,
        })
    }

    /// Voxelizes `bvh`'s mesh on `grid`, waiting for the GPU to count the bricks between
    /// the passes. For tests and tools that block; see [`Self::prepare`] to spread the work
    /// over frames. Returns the field and how many bricks it took, as many as the mesh
    /// needs: no budget limits them here, only the GPU's largest pool, past which it fails.
    pub fn voxelize(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bvh: &Bvh,
        grid: &SdfGrid,
    ) -> Result<(SparseSdf, u32), VoxelizeError> {
        let mut voxelization = self.prepare(device, bvh, grid);
        let mut encoder = device.create_command_encoder(&Default::default());
        self.record_coarse(device, &mut encoder, &voxelization, 0..u32::MAX, None);
        let count = self.record_choose(&mut encoder, &voxelization);
        queue.submit([encoder.finish()]);
        count.start();
        let count = count.wait(device)?;
        self.give_pool(device, &mut voxelization, count)?;
        let mut encoder = device.create_command_encoder(&Default::default());
        self.record_bricks(device, &mut encoder, &voxelization, 0..count, None);
        queue.submit([encoder.finish()]);
        Ok((voxelization.into_field(), count))
    }

    /// Uploads `bvh`'s mesh to voxelize on `grid`.
    pub fn prepare(&self, device: &wgpu::Device, bvh: &Bvh, grid: &SdfGrid) -> Voxelization {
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
        // The pool is made once the bricks are counted.
        let field = SparseSdf::new(device, grid, 0).expect("one brick fits any GPU");
        let corners = (sparse::cells(grid) + 1).as_u64vec3().element_product();
        let sided = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill corners fixing the sign"),
            size: corners.max(1) * 4,
            usage: storage,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill brick count readback"),
            size: 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = |label, layout, entries: &[(u32, &wgpu::Buffer)]| {
            let entries: Vec<_> = entries
                .iter()
                .map(|&(binding, buffer)| wgpu::BindGroupEntry {
                    binding,
                    resource: buffer.as_entire_binding(),
                })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &entries,
            })
        };
        Voxelization {
            mesh: bind(
                "distill voxelize mesh",
                &self.mesh_layout,
                &[(0, &triangles), (1, &nodes), (2, &dipoles), (3, &boundary)],
            ),
            corners: bind(
                "distill voxelize corners",
                &self.corners_layout,
                &[(0, field.grid_uniform()), (1, field.coarse()), (2, &sided)],
            ),
            grid: bind(
                "distill voxelize grid",
                &self.grid_layout,
                &[(0, field.grid_uniform())],
            ),
            cells: bind(
                "distill voxelize cells",
                &self.cells_layout,
                &[
                    (0, field.table()),
                    (1, field.brick_cells()),
                    (2, field.counter()),
                ],
            ),
            brick_cells: bind(
                "distill voxelize brick cells",
                &self.brick_cells_layout,
                &[(1, field.brick_cells())],
            ),
            field,
            count: Arc::new(WordProbe::new(readback)),
            bricks: None,
            base: None,
        }
    }

    /// Makes ready to extend `base`, a field voxelized from the same mesh on the same grid
    /// holding `bricks` bricks, with bricks for the cells `demand` marks that have none.
    /// Record [`Self::record_extend`] in place of the coarse grid and choosing, then give
    /// the pool, [`Self::record_copy_base`], and the bricks from
    /// [`Voxelization::first_new_brick`] on.
    pub fn prepare_extension(
        &self,
        device: &wgpu::Device,
        bvh: &Bvh,
        base: Arc<SparseSdf>,
        bricks: u32,
        demand: &Demand,
    ) -> Voxelization {
        let mut voxelization = self.prepare(device, bvh, base.grid());
        let field = &voxelization.field;
        let cells = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill voxelize extend"),
            layout: &self.extend_layout,
            entries: &[
                (0, field.table()),
                (1, field.brick_cells()),
                (2, field.counter()),
                (3, base.table()),
                (4, demand.buffer()),
            ]
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }),
        });
        voxelization.base = Some(Base {
            field: base,
            bricks,
            cells,
        });
        voxelization
    }

    /// Records giving the cells of an extension their bricks, the field extended's in
    /// their slots and those marked after: see [`Self::prepare_extension`]. Once the
    /// encoder is submitted, start reading the count it returns, of all the bricks.
    ///
    /// # Panics
    ///
    /// If `voxelization` extends no field.
    pub fn record_extend(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
    ) -> BrickCount {
        let base = voxelization.base.as_ref().expect("an extension");
        let field = &voxelization.field;
        encoder.copy_buffer_to_buffer(base.field.coarse(), 0, field.coarse(), 0, None);
        encoder.copy_buffer_to_buffer(base.field.counter(), 0, field.counter(), 0, 4);
        let n = sparse::cells(field.grid());
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize extend"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.extend);
        pass.set_bind_group(1, &voxelization.grid, &[]);
        pass.set_bind_group(2, &base.cells, &[]);
        pass.dispatch_workgroups(
            n.x.div_ceil(WORKGROUP_SIZE),
            n.y.div_ceil(WORKGROUP_SIZE),
            n.z.div_ceil(WORKGROUP_SIZE),
        );
        drop(pass);
        encoder.copy_buffer_to_buffer(field.counter(), 0, voxelization.count.buffer(), 0, 4);
        BrickCount::from_probe(voxelization.count.clone())
    }

    /// Records copying the bricks of the field an extension extends into its pool, once
    /// given: nothing for a field voxelized afresh.
    pub fn record_copy_base(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        voxelization: &Voxelization,
    ) {
        let Some(base) = &voxelization.base else {
            return;
        };
        if base.bricks == 0 {
            return;
        }
        let from = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill voxelize copy"),
            layout: &self.copy_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(base.field.pool_view()),
            }],
        });
        let group = self.part_group(
            device,
            &self.bricks_layout,
            0..base.bricks,
            &[wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(voxelization.field.pool_view()),
            }],
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize copy"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.copy);
        pass.set_bind_group(2, &from, &[]);
        pass.set_bind_group(3, &group, &[]);
        pass.dispatch_workgroups(
            base.bricks.min(MAX_WORKGROUPS),
            base.bricks.div_ceil(MAX_WORKGROUPS),
            1,
        );
    }

    /// The bind group saying which `part` of the work a pass does, with `entries` after it.
    fn part_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        part: Range<u32>,
        entries: &[wgpu::BindGroupEntry],
    ) -> wgpu::BindGroup {
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("distill voxelize part"),
            contents: bytemuck::bytes_of(&GpuPart {
                first: part.start,
                end: part.end,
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
        let n = sparse::cells(voxelization.field.grid()) + 1;
        let layers = layers.start..layers.end.min(n.z);
        if layers.is_empty() {
            return;
        }
        let group = self.part_group(device, &self.part_layout, layers.clone(), &[]);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize coarse"),
            timestamp_writes: timer.map(PassTimer::writes),
        });
        pass.set_pipeline(&self.coarse);
        pass.set_bind_group(0, &voxelization.mesh, &[]);
        pass.set_bind_group(1, &voxelization.corners, &[]);
        pass.set_bind_group(3, &group, &[]);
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
        let n = sparse::cells(voxelization.field.grid());
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize choose"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.choose);
        pass.set_bind_group(1, &voxelization.corners, &[]);
        pass.set_bind_group(2, &voxelization.cells, &[]);
        pass.dispatch_workgroups(
            n.x.div_ceil(WORKGROUP_SIZE),
            n.y.div_ceil(WORKGROUP_SIZE),
            n.z.div_ceil(WORKGROUP_SIZE),
        );
        drop(pass);
        encoder.copy_buffer_to_buffer(
            voxelization.field.counter(),
            0,
            voxelization.count.buffer(),
            0,
            4,
        );
        BrickCount::from_probe(voxelization.count.clone())
    }

    /// Gives `voxelization`'s field a pool for its `count` bricks, as [`BrickCount`] read
    /// it.
    pub fn give_pool(
        &self,
        device: &wgpu::Device,
        voxelization: &mut Voxelization,
        count: u32,
    ) -> Result<(), TooManyBricks> {
        voxelization.field.set_capacity(device, count)?;
        voxelization.bricks = Some(count);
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
        let count = voxelization.bricks.expect("the bricks have a pool");
        let bricks = bricks.start..bricks.end.min(count);
        if bricks.is_empty() {
            return;
        }
        let group = self.part_group(
            device,
            &self.bricks_layout,
            bricks.clone(),
            &[wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(voxelization.field.pool_view()),
            }],
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill voxelize bricks"),
            timestamp_writes: timer.map(PassTimer::writes),
        });
        pass.set_pipeline(&self.bricks);
        pass.set_bind_group(0, &voxelization.mesh, &[]);
        pass.set_bind_group(1, &voxelization.grid, &[]);
        pass.set_bind_group(2, &voxelization.brick_cells, &[]);
        pass.set_bind_group(3, &group, &[]);
        let count = bricks.len() as u32;
        pass.dispatch_workgroups(count.min(MAX_WORKGROUPS), count.div_ceil(MAX_WORKGROUPS), 1);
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
        let n = sparse::cells(self.field.grid()) + 1;
        (n.z, u64::from(n.x) * u64::from(n.y))
    }

    /// The first brick to sample: past those of the field this extends, if it does.
    pub fn first_new_brick(&self) -> u32 {
        self.base.as_ref().map_or(0, |base| base.bricks)
    }

    /// Whether this extends a field voxelized before, rather than voxelizing afresh.
    pub fn is_extension(&self) -> bool {
        self.base.is_some()
    }

    /// The field, once every brick is recorded.
    pub fn into_field(self) -> SparseSdf {
        self.field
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

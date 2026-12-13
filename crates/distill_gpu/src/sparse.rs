//! A sparse field on the GPU: a coarse grid holding the field at every cell's corners, and
//! bricks of fine voxels in the cells near the surface. See `sparse.wesl`, and
//! `distill_core::SparseField`, which reads the same field on the CPU.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use distill_core::{BRICK, SdfGrid};
use glam::UVec3;
use wgpu::util::DeviceExt;

use crate::{
    PassTimer,
    shaders::{self, ShaderError},
    voxelize::{GpuSdfGrid, SDF_FORMAT},
};

/// Values a brick holds along each side: its own [`BRICK`]³ voxels and the next cell's
/// first layer. Must match `SIDE` in `sparse.wesl`.
pub const BRICK_SIDE: u32 = BRICK + 1;

/// Values each brick holds.
pub const BRICK_VOXELS: u32 = BRICK_SIDE * BRICK_SIDE * BRICK_SIDE;

/// Must match the `@workgroup_size` of `densify.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// Cells along each axis of `grid`.
pub(crate) fn cells(grid: &SdfGrid) -> UVec3 {
    (grid.resolution + BRICK - 1) / BRICK
}

/// Why a pool could not be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{count} bricks are more than this GPU's largest 3D texture, {side} texels a side, holds")]
pub struct TooManyBricks {
    pub count: u32,
    pub side: u32,
}

/// A field held sparsely on the GPU, for one grid: its coarse grid, its table of bricks and
/// the pool they are in. Whatever writes it fills them; see [`crate::Voxelizer`].
pub struct SparseSdf {
    grid: SdfGrid,
    grid_uniform: wgpu::Buffer,
    /// The field at the cells' corners, in voxels, `cells + 1` along each axis, x fastest.
    coarse: wgpu::Buffer,
    /// Each cell's brick, or none.
    table: wgpu::Buffer,
    /// Each brick's cell, as many as there are cells.
    brick_cells: wgpu::Buffer,
    /// How many bricks were given out, which can pass the pool's capacity, then the
    /// arguments of an indirect dispatch over those in the pool.
    counter: wgpu::Buffer,
    pool: Pool,
}

/// The bricks' pool: a 3D atlas of bricks, each [`BRICK_SIDE`]³ texels.
struct Pool {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// Bricks it holds.
    capacity: u32,
}

impl SparseSdf {
    /// A field for `grid` with room for `capacity` bricks, holding nothing yet.
    pub fn new(
        device: &wgpu::Device,
        grid: &SdfGrid,
        capacity: u32,
    ) -> Result<Self, TooManyBricks> {
        let cells = cells(grid);
        let storage = wgpu::BufferUsages::STORAGE;
        let words = |label, count: u64, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: count.max(1) * 4,
                usage: storage | usage,
                mapped_at_creation: false,
            })
        };
        let corners = (cells + 1).as_u64vec3().element_product();
        let cell_count = cells.as_u64vec3().element_product();
        Ok(Self {
            grid: *grid,
            grid_uniform: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("distill sparse grid"),
                contents: bytemuck::bytes_of(&GpuSdfGrid::from(grid)),
                usage: wgpu::BufferUsages::UNIFORM,
            }),
            coarse: words("distill coarse", corners, wgpu::BufferUsages::COPY_SRC),
            table: words(
                "distill brick table",
                cell_count,
                wgpu::BufferUsages::COPY_SRC,
            ),
            brick_cells: words(
                "distill brick cells",
                cell_count,
                wgpu::BufferUsages::empty(),
            ),
            counter: words(
                "distill brick count",
                4,
                wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::INDIRECT,
            ),
            pool: Pool::new(device, capacity)?,
        })
    }

    pub fn grid(&self) -> &SdfGrid {
        &self.grid
    }

    /// Bricks the pool holds.
    pub fn capacity(&self) -> u32 {
        self.pool.capacity
    }

    /// Bytes the pool takes on the GPU.
    pub fn pool_bytes(&self) -> u64 {
        let size = self.pool.texture.size();
        u64::from(size.width)
            * u64::from(size.height)
            * u64::from(size.depth_or_array_layers)
            * u64::from(crate::SDF_TEXEL_BYTES)
    }

    /// Makes the pool hold `capacity` bricks, dropping what it held.
    pub fn set_capacity(
        &mut self,
        device: &wgpu::Device,
        capacity: u32,
    ) -> Result<(), TooManyBricks> {
        self.pool = Pool::new(device, capacity)?;
        Ok(())
    }

    /// The most bricks a pool on `device` holds: as many as its largest 3D texture does.
    pub fn most_bricks(device: &wgpu::Device) -> u32 {
        let most = device.limits().max_texture_dimension_3d / BRICK_SIDE;
        most.saturating_mul(most).saturating_mul(most)
    }

    pub(crate) fn grid_uniform(&self) -> &wgpu::Buffer {
        &self.grid_uniform
    }

    pub(crate) fn coarse(&self) -> &wgpu::Buffer {
        &self.coarse
    }

    pub(crate) fn table(&self) -> &wgpu::Buffer {
        &self.table
    }

    pub(crate) fn brick_cells(&self) -> &wgpu::Buffer {
        &self.brick_cells
    }

    pub(crate) fn counter(&self) -> &wgpu::Buffer {
        &self.counter
    }

    pub(crate) fn pool_texture(&self) -> &wgpu::Texture {
        &self.pool.texture
    }

    pub(crate) fn pool_view(&self) -> &wgpu::TextureView {
        &self.pool.view
    }

    /// The layout of the bind group [`Self::read_group`] makes: `sparse.wesl`'s group 0.
    pub(crate) fn read_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let storage = |binding| {
            entry(
                binding,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            )
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distill sparse field"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                storage(1),
                storage(2),
                entry(
                    3,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                ),
            ],
        })
    }

    /// The bind group reading this field through `sparse.wesl`, in `layout` from
    /// [`Self::read_layout`].
    pub(crate) fn read_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill sparse field"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.grid_uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.coarse.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.table.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.pool.view),
                },
            ],
        })
    }
}

impl Pool {
    /// A pool of at least `capacity` bricks, at least one, laid out as an atlas no wider than
    /// the device's largest 3D texture along any axis.
    fn new(device: &wgpu::Device, capacity: u32) -> Result<Self, TooManyBricks> {
        let side = device.limits().max_texture_dimension_3d;
        let most = (side / BRICK_SIDE).max(1);
        if capacity > SparseSdf::most_bricks(device) {
            return Err(TooManyBricks {
                count: capacity,
                side,
            });
        }
        let across = capacity.clamp(1, most);
        let down = capacity.div_ceil(across).clamp(1, most);
        let deep = capacity.div_ceil(across * down).max(1);
        if deep > most {
            return Err(TooManyBricks {
                count: capacity,
                side,
            });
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
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Ok(Self {
            view: texture.create_view(&Default::default()),
            texture,
            capacity: across * down * deep,
        })
    }
}

/// `Layers` in `densify.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuLayers {
    first: u32,
    end: u32,
}

/// Writes a [`SparseSdf`] out as a dense texture, for what still reads one.
pub struct Densifier {
    pipeline: wgpu::ComputePipeline,
    read_layout: wgpu::BindGroupLayout,
    write_layout: wgpu::BindGroupLayout,
}

impl Densifier {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        let module = shaders::compile(shaders::DENSIFY)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("distill densify"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        });
        let read_layout = SparseSdf::read_layout(device);
        let write_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distill densify"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: SDF_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D3,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("distill densify"),
            bind_group_layouts: &[Some(&read_layout), Some(&write_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("distill densify"),
            layout: Some(&layout),
            module: &shader,
            entry_point: Some("densify"),
            compilation_options: Default::default(),
            cache: None,
        });
        Ok(Self {
            pipeline,
            read_layout,
            write_layout,
        })
    }

    /// Records a pass writing `layers` of `field`, along z, into `target`, which must view
    /// a texture made from [`crate::sdf_texture_descriptor`] for its grid; timed by `timer`
    /// if given.
    pub fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        field: &SparseSdf,
        target: &wgpu::TextureView,
        layers: Range<u32>,
        timer: Option<&PassTimer>,
    ) {
        let n = field.grid.resolution;
        let layers = layers.start..layers.end.min(n.z);
        if layers.is_empty() {
            return;
        }
        let read = field.read_group(device, &self.read_layout);
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("distill densify layers"),
            contents: bytemuck::bytes_of(&GpuLayers {
                first: layers.start,
                end: layers.end,
            }),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let write = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill densify"),
            layout: &self.write_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(target),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill densify"),
            timestamp_writes: timer.map(PassTimer::writes),
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &read, &[]);
        pass.set_bind_group(1, &write, &[]);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaders::tests::binding_size;

    #[test]
    fn densify_validates_and_matches_uploaded_layouts() {
        let module = shaders::compile(shaders::DENSIFY).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            binding_size(&module, "layers") as usize,
            size_of::<GpuLayers>()
        );
        // Imported, the field's bindings are renamed: check them in their own module.
        let sparse = shaders::LIBRARY
            .into_iter()
            .find(|file| file.name == "sparse")
            .unwrap();
        let module = shaders::compile(sparse).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            binding_size(&module, "grid") as usize,
            size_of::<GpuSdfGrid>()
        );
    }
}

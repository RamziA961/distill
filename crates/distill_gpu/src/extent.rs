//! Where a field of corners alone reaches: a rough look at a pipeline's result over a large
//! grid, from its cells' corners, to fit the grid it runs on before running it there. See
//! [`crate::Voxelizer::voxelize_corners`] and [`crate::StepRunner::run_corners`].

use distill_core::{Aabb, SdfGrid};
use glam::Vec3;

use crate::{
    FaceMinimums, ReadbackError, SparseSdf,
    faces::from_key,
    readback::WordProbe,
    shaders::{self, ShaderError},
    sparse,
};

/// Must match `@workgroup_size` of `extent` in `extent.wesl`.
const WORKGROUP_SIZE: u32 = 4;
/// `Found` in `extent.wesl`: six face keys, then the box's lowest and highest points, three
/// words each.
const FOUND_WORDS: usize = 12;

/// Where a field reaches, from its cells' corners alone, as an [`ExtentCheck`] finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerExtent {
    /// The lowest corner value on each face of the grid, in model units, in the order -x,
    /// +x, -y, +y, -z, +z.
    pub lowest: FaceMinimums,
    /// The box of the corners inside and of where the surface crosses the edges between
    /// corners, the line between their values passing zero, in voxels (a voxel's centre at
    /// its index), or `None` if no corner is inside. From signs and where values cross
    /// zero, so it holds however steep the field. A flat surface is placed exactly; a
    /// curved one can bulge a little past the crossings, and detail finer than a cell can
    /// lie between corners unseen.
    pub solid: Option<(Vec3, Vec3)>,
}

impl CornerExtent {
    /// Whether a corner on face `face`, in [`FaceMinimums`] order, is inside: the solid
    /// reaches the face and is cut off there.
    pub fn touches(&self, face: usize) -> bool {
        self.lowest[face] < 0.0
    }

    /// [`Self::solid`] on `grid`, the grid it was found on, in model units.
    pub fn solid_bounds(&self, grid: &SdfGrid) -> Option<Aabb> {
        let point = |voxels: Vec3| grid.min + (voxels + 0.5) * grid.voxel_size;
        self.solid
            .map(|(low, high)| Aabb::new(point(low), point(high)))
    }
}

/// Finds where a field reaches from its cells' corners: see [`CornerExtent`].
pub struct ExtentCheck {
    pipeline: wgpu::ComputePipeline,
    read_layout: wgpu::BindGroupLayout,
    layout: wgpu::BindGroupLayout,
}

impl ExtentCheck {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        let module = shaders::compile(shaders::EXTENT)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("distill extent"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        });
        let read_layout = SparseSdf::read_layout(device);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distill extent"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("distill extent"),
            bind_group_layouts: &[Some(&read_layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("extent"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("extent"),
            compilation_options: Default::default(),
            cache: None,
        });
        Ok(Self {
            pipeline,
            read_layout,
            layout,
        })
    }

    /// Records the pass finding where `field` reaches from its cells' corners. Once the
    /// encoder is submitted, [`ExtentProbe::start`] reads the result back.
    pub fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        field: &SparseSdf,
    ) -> ExtentProbe {
        let bytes = (FOUND_WORDS * size_of::<u32>()) as u64;
        let found = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill extent"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill extent readback"),
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill extent"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: found.as_entire_binding(),
            }],
        });
        // Cleared to zero: nothing found yet, see `extent.wesl`.
        encoder.clear_buffer(&found, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("distill extent"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &field.read_group(device, &self.read_layout), &[]);
            pass.set_bind_group(1, &group, &[]);
            pass.set_pipeline(&self.pipeline);
            let groups = (sparse::cells(field.grid()) + 1).map(|n| n.div_ceil(WORKGROUP_SIZE));
            pass.dispatch_workgroups(groups.x, groups.y, groups.z);
        }
        encoder.copy_buffer_to_buffer(&found, 0, &readback, 0, bytes);
        ExtentProbe(WordProbe::new(readback))
    }
}

/// An [`ExtentCheck`] on its way back from the GPU. Call [`Self::start`] once the encoder
/// it was recorded into is submitted, then [`Self::poll`] until it gives the result.
#[derive(Clone, Debug)]
pub struct ExtentProbe(WordProbe);

impl ExtentProbe {
    /// Starts reading the result back, after the work submitted so far.
    pub fn start(&self) {
        self.0.start();
    }

    /// The result once it is back, without waiting for it.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<CornerExtent, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| report(&words)))
    }

    /// Waits for the result. For tests and tools that block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<CornerExtent, ReadbackError> {
        self.0.wait(device).map(|words| report(&words))
    }
}

/// What `Found` in `extent.wesl` holds, as words.
fn report(words: &[u32]) -> CornerExtent {
    let key = |at: usize| Vec3::from_array(std::array::from_fn(|axis| from_key(words[at + axis])));
    CornerExtent {
        lowest: std::array::from_fn(|face| from_key(!words[face])),
        solid: (words[9] != 0).then(|| {
            let low = Vec3::from_array(std::array::from_fn(|axis| from_key(!words[6 + axis])));
            (low, key(9))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The field's bindings, its grid among them, are `sparse_field`'s, checked with it.
    #[test]
    fn kernel_validates() {
        shaders::compile(shaders::EXTENT).unwrap_or_else(|e| panic!("{e}"));
    }
}

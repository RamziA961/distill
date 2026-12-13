//! How steep a field is, so that what marches it can tell how far its values can be
//! trusted as distances.

use crate::{
    ReadbackError, SparseSdf,
    readback::WordProbe,
    shaders::{self, ShaderError},
};

/// Must match `@workgroup_size` in `steepness.wesl`.
const WORKGROUP_SIZE: u32 = 4;
const WORD: u64 = size_of::<u32>() as u64;

/// Finds how steep sparse fields are: the most each one's value changes per voxel width,
/// the larger of the biggest change to a neighbour along an axis and the length of the
/// field's gradient, however it slopes across the axes. A true distance is about 1; a
/// field a script made twice as steep is 2, and marching it by its values would step twice
/// as far as is safe. Values that are not finite are left out. `steepness.wesl` says why
/// both measures are taken.
pub struct SteepnessCheck {
    pipeline: wgpu::ComputePipeline,
    read_layout: wgpu::BindGroupLayout,
    layout: wgpu::BindGroupLayout,
}

impl SteepnessCheck {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        let module = shaders::compile(shaders::STEEPNESS)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("distill steepness"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        });
        let read_layout = SparseSdf::read_layout(device);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distill steepness"),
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
            label: Some("distill steepness"),
            bind_group_layouts: &[Some(&read_layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("distill steepness"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Ok(Self {
            pipeline,
            read_layout,
            layout,
        })
    }

    /// Records passes that find how steep each of `fields` is, in order. Once the encoder
    /// is submitted, [`SteepnessProbe::start`] reads the result back. `None` without
    /// fields.
    pub fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        fields: &[&SparseSdf],
    ) -> Option<SteepnessProbe> {
        if fields.is_empty() {
            return None;
        }
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill steepness readback"),
            size: fields.len() as u64 * WORD,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        for (slot, field) in fields.iter().enumerate() {
            let groups = field.grid().resolution.map(|n| n.div_ceil(WORKGROUP_SIZE));
            let steepest = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("distill steepness"),
                size: WORD,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("distill steepness"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: steepest.as_entire_binding(),
                }],
            });
            // Cleared to zero: none found yet, see `steepness.wesl`.
            encoder.clear_buffer(&steepest, 0, None);
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("distill steepness"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &field.read_group(device, &self.read_layout), &[]);
                pass.set_bind_group(1, &bind_group, &[]);
                pass.dispatch_workgroups(groups.x, groups.y, groups.z);
            }
            encoder.copy_buffer_to_buffer(&steepest, 0, &readback, slot as u64 * WORD, WORD);
        }
        Some(SteepnessProbe(WordProbe::new(readback)))
    }
}

/// A [`SteepnessCheck`] on its way back from the GPU: how steep each field is, in the
/// order they were given. Call [`Self::start`] once the encoder it was recorded into is
/// submitted, then [`Self::poll`] until it gives the result.
#[derive(Clone, Debug)]
pub struct SteepnessProbe(WordProbe);

impl SteepnessProbe {
    /// Starts reading the result back, after the work submitted so far.
    pub fn start(&self) {
        self.0.start();
    }

    /// The result once it is back, without waiting for it.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<Vec<f32>, ReadbackError>> {
        Some(self.0.poll(device)?.map(|words| floats(&words)))
    }

    /// Waits for the result. For tests and tools that block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<Vec<f32>, ReadbackError> {
        self.0.wait(device).map(|words| floats(&words))
    }
}

fn floats(words: &[u32]) -> Vec<f32> {
    words.iter().copied().map(f32::from_bits).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The field's bindings, its grid among them, are `sparse_field`'s, checked with it.
    #[test]
    fn kernel_validates() {
        shaders::compile(shaders::STEEPNESS).unwrap_or_else(|e| panic!("{e}"));
    }
}

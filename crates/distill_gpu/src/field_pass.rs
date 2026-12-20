//! What the checks that read a field have in common: a compute pass over a sparse field
//! that gathers what it finds into a few words of a buffer cleared to zero, copied out to
//! be read back without waiting.

use glam::UVec3;

use crate::{
    SparseSdf,
    shaders::{self, ShaderError, ShaderFile},
};

/// A shader's entry points, each run over a sparse field bound as `sparse_field.wesl`
/// binds it, with a buffer of words at group 1, binding 0, to write what it finds into.
pub(crate) struct FieldPass {
    label: &'static str,
    /// The words each field's passes find.
    words: usize,
    pipelines: Vec<wgpu::ComputePipeline>,
    read_layout: wgpu::BindGroupLayout,
    layout: wgpu::BindGroupLayout,
}

impl FieldPass {
    /// Builds a pipeline for each of `entry_points` of `file`, which find `words` words
    /// for each field.
    pub(crate) fn new(
        device: &wgpu::Device,
        file: ShaderFile,
        label: &'static str,
        entry_points: &[&str],
        words: usize,
    ) -> Result<Self, ShaderError> {
        let module = shaders::compile(file)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        });
        let read_layout = SparseSdf::read_layout(device);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(label),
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
            label: Some(label),
            bind_group_layouts: &[Some(&read_layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = entry_points
            .iter()
            .map(|&entry_point| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry_point),
                    layout: Some(&pipeline_layout),
                    module: &shader,
                    entry_point: Some(entry_point),
                    compilation_options: Default::default(),
                    cache: None,
                })
            })
            .collect();
        Ok(Self {
            label,
            words,
            pipelines,
            read_layout,
            layout,
        })
    }

    /// A buffer to copy what is found of `fields` fields into and read it back from.
    pub(crate) fn readback(&self, device: &wgpu::Device, fields: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(self.label),
            size: (fields * self.words * size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Records each entry point over `field` in turn, the one at index `i` in
    /// `workgroups[i]` workgroups, into words cleared to zero, then copies them into
    /// `readback` as the `slot`th field's.
    pub(crate) fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        field: &SparseSdf,
        workgroups: &[UVec3],
        readback: &wgpu::Buffer,
        slot: usize,
    ) {
        debug_assert_eq!(workgroups.len(), self.pipelines.len());
        let bytes = (self.words * size_of::<u32>()) as u64;
        let found = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(self.label),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(self.label),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: found.as_entire_binding(),
            }],
        });
        // Zero stands for nothing found yet in each check's shader.
        encoder.clear_buffer(&found, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(self.label),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &field.read_group(device, &self.read_layout), &[]);
            pass.set_bind_group(1, &group, &[]);
            for (pipeline, groups) in self.pipelines.iter().zip(workgroups) {
                pass.set_pipeline(pipeline);
                pass.dispatch_workgroups(groups.x, groups.y, groups.z);
            }
        }
        encoder.copy_buffer_to_buffer(&found, 0, readback, slot as u64 * bytes, bytes);
    }
}

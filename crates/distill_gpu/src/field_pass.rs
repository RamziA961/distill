//! What the checks that read a field have in common: a compute pass over a sparse field
//! that gathers what it finds into a few words of a buffer cleared to zero, copied out to
//! be read back without waiting.

use glam::UVec3;

use crate::{
    SparseSdf,
    shaders::{self, ShaderError, ShaderFile},
    wgpu_helpers::{
        buffer, buffer_group, group_layout, pipeline, pipeline_layout, read_write, readback_buffer,
        shader,
    },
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
        let shader = shader(device, label, shaders::compile(file)?);
        let read_layout = SparseSdf::read_layout(device);
        let layout = group_layout(device, label, &[read_write(0)]);
        let pipeline_layout = pipeline_layout(device, label, &[Some(&read_layout), Some(&layout)]);
        let pipelines = entry_points
            .iter()
            .map(|entry_point| pipeline(device, &pipeline_layout, &shader, entry_point, &[]))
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
        let bytes = fields * self.words * size_of::<u32>();
        readback_buffer(device, self.label, bytes as u64)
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
        let found = buffer(
            device,
            self.label,
            bytes,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let group = buffer_group(device, self.label, &self.layout, &[(0, &found)]);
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

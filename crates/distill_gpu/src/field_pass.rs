//! The shared part of the checks that read a field. Each check is a compute pass over a sparse
//! field that writes what it finds into a few words. The words start at zero, and are copied out
//! so that they can be read back without waiting.

use distill_script::shaders::{ShaderError, ShaderFile};
use glam::UVec3;

use crate::{
    SparseSdf,
    compiling::compile,
    shaders,
    wgpu_helpers::{
        buffer, buffer_group, group_layout, pipeline, pipeline_layout, read_write, readback_buffer,
        shader,
    },
};

/// The entry points of a shader that checks a sparse field. The field is bound as
/// `sparse_field.wesl` binds it. The buffer of words to write results into is at group 1,
/// binding 0.
pub(crate) struct FieldPass {
    label: &'static str,
    /// The number of words that the passes find for each field.
    words: usize,
    pipelines: Vec<wgpu::ComputePipeline>,
    read_layout: wgpu::BindGroupLayout,
    layout: wgpu::BindGroupLayout,
}

impl FieldPass {
    /// Builds a pipeline for each of `entry_points` in `file`. Together they find `words` words
    /// for each field.
    pub(crate) async fn new(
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
        let pipelines = compile(device, || {
            entry_points
                .iter()
                .map(|entry_point| pipeline(device, &pipeline_layout, &shader, entry_point, &[]))
                .collect()
        })
        .await;
        Ok(Self {
            label,
            words,
            pipelines,
            read_layout,
            layout,
        })
    }

    /// A buffer that the results for `fields` fields are copied into, to be read back.
    pub(crate) fn readback(&self, device: &wgpu::Device, fields: usize) -> wgpu::Buffer {
        let bytes = fields * self.words * size_of::<u32>();
        readback_buffer(device, self.label, bytes as u64)
    }

    /// Runs every entry point on `field`, in order, using `workgroups[i]` workgroups for entry
    /// point `i`. The results are written into words cleared to zero, then copied into
    /// `readback` at the place for field number `slot`.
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
        // In every check's shader, zero means that nothing has been found yet.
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

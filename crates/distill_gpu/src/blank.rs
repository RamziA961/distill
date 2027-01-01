//! Makes empty fields, for objects that have no mesh.

use bytemuck::{Pod, Zeroable};
use distill_core::SdfGrid;
use distill_script::shaders::ShaderError;

use crate::{
    compiling::compile,
    shaders,
    sparse::{self, SparseSdf},
    wgpu_helpers::{
        buffer_group, dispatch_over, group_layout, pipeline, pipeline_layout, read_write, shader,
        uniform, uniform_buffer,
    },
};

/// Must match `@workgroup_size` of `fill` in `blank.wesl`.
const WORKGROUP_SIZE: u32 = 4;

/// Mirrors `Blank` in `blank.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuBlank {
    resolution: [u32; 3],
    value: f32,
}

/// Makes empty fields. An object with no mesh starts from one, and its steps add the shapes.
///
/// An empty field has the same large distance everywhere, which means that there is no surface
/// nearby. For an object with a mesh, use a [`Voxelizer`](crate::Voxelizer).
pub struct BlankFields {
    fill: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl BlankFields {
    /// Compiles the shader and builds its pass. Do this once.
    pub async fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        let shader = shader(device, "distill blank", shaders::compile(shaders::BLANK)?);
        let layout = group_layout(
            device,
            "distill blank",
            &[uniform(0), read_write(1), read_write(2)],
        );
        let pipeline_layout = pipeline_layout(device, "distill blank", &[Some(&layout)]);
        let fill = || pipeline(device, &pipeline_layout, &shader, "fill", &[]);
        Ok(Self {
            fill: compile(device, fill).await,
            layout,
        })
    }

    /// Makes a field on `grid` that has the value `distance` everywhere, in model units. The work
    /// is recorded into `encoder`, and the field is written once the encoder is submitted.
    ///
    /// The field has no bricks, but all its values are exact. Give it to a step with
    /// [`Band::EVERYWHERE`](crate::Band::EVERYWHERE).
    pub fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        grid: &SdfGrid,
        distance: f32,
    ) -> SparseSdf {
        let field = SparseSdf::new(device, grid, 0).expect("one brick fits any GPU");
        let blank = uniform_buffer(
            device,
            "distill blank",
            &GpuBlank {
                resolution: grid.resolution.to_array(),
                value: distance / grid.voxel_size,
            },
        );
        let group = buffer_group(
            device,
            "distill blank",
            &self.layout,
            &[(0, &blank), (1, field.coarse()), (2, field.table())],
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("distill blank"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.fill);
        pass.set_bind_group(0, &group, &[]);
        dispatch_over(&mut pass, WORKGROUP_SIZE, sparse::cells(grid) + 1);
        drop(pass);
        field
    }
}

//! Whether a field reaches its grid's edge: the lowest value on each face of the grid, and
//! the box around the voxels inside the solid.

use std::sync::{Arc, OnceLock};

use distill_core::{Aabb, SdfGrid};
use glam::UVec3;
use wgpu::util::DeviceExt;

use crate::{
    ReadbackError,
    shaders::{self, ShaderError},
    voxelize::GpuSdfGrid,
};

/// Must match `@workgroup_size` of `faces` in `faces.wesl`.
const FACE_WORKGROUP_SIZE: u32 = 8;
/// Must match `@workgroup_size` of `solid` in `faces.wesl`.
const SOLID_WORKGROUP_SIZE: u32 = 4;
/// `Found` in `faces.wesl`: six face keys, then three lowest and three highest indices.
const FOUND_BYTES: u64 = 12 * size_of::<u32>() as u64;

/// The lowest value of a field on each face of its grid, in the order -x, +x, -y, +y, -z,
/// +z. A value under zero means the solid reaches that face, and is cut off there.
pub type FaceMinimums = [f32; 6];

/// Where a field reaches its grid's edge, as a [`FaceCheck`] finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceReport {
    /// The lowest value on each face.
    pub lowest: FaceMinimums,
    /// The voxels inside the solid, from the lowest index along each axis to one past the
    /// highest, or `None` if there are none.
    pub solid: Option<(UVec3, UVec3)>,
}

impl FaceReport {
    /// The box the voxels inside the solid fill on `grid`, the grid it was found on, in
    /// model units: from the low side of the lowest to the high side of the highest.
    pub fn solid_bounds(&self, grid: &SdfGrid) -> Option<Aabb> {
        self.solid.map(|(min, max)| {
            Aabb::new(
                grid.min + min.as_vec3() * grid.voxel_size,
                grid.min + max.as_vec3() * grid.voxel_size,
            )
        })
    }
}

/// Finds the lowest value of an SDF texture on each face of its grid, and the box of its
/// voxels inside the solid.
pub struct FaceCheck {
    faces: wgpu::ComputePipeline,
    solid: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl FaceCheck {
    pub fn new(device: &wgpu::Device) -> Result<Self, ShaderError> {
        let module = shaders::compile(shaders::FACES)?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("distill faces"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("distill faces"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("distill faces"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry_point| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Ok(Self {
            faces: pipeline("faces"),
            solid: pipeline("solid"),
            layout,
        })
    }

    /// Records passes that find the lowest value of `field`, a texture made from
    /// [`crate::sdf_texture_descriptor`] for `grid`, on each face of the grid, and the box
    /// of its voxels inside the solid. Once the
    /// encoder is submitted, [`FaceProbe::start`] reads the result back.
    pub fn record(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        grid: &SdfGrid,
        field: &wgpu::TextureView,
    ) -> FaceProbe {
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("distill faces grid"),
            contents: bytemuck::bytes_of(&GpuSdfGrid::from(grid)),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let lowest = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill faces"),
            size: FOUND_BYTES,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("distill faces readback"),
            size: FOUND_BYTES,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("distill faces"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(field),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: lowest.as_entire_binding(),
                },
            ],
        });

        // Cleared to zero: no value yet, see `faces.wesl`.
        encoder.clear_buffer(&lowest, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("distill faces"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &bind_group, &[]);
            pass.set_pipeline(&self.faces);
            let side = grid.resolution.max_element().div_ceil(FACE_WORKGROUP_SIZE);
            pass.dispatch_workgroups(side, side, 6);
            pass.set_pipeline(&self.solid);
            let groups = grid.resolution.map(|n| n.div_ceil(SOLID_WORKGROUP_SIZE));
            pass.dispatch_workgroups(groups.x, groups.y, groups.z);
        }
        encoder.copy_buffer_to_buffer(&lowest, 0, &readback, 0, FOUND_BYTES);
        FaceProbe {
            buffer: readback,
            mapped: Arc::new(OnceLock::new()),
        }
    }
}

/// A [`FaceCheck`] on its way back from the GPU. Call [`Self::start`] once the encoder it
/// was recorded into is submitted, then [`Self::poll`] until it gives the result.
#[derive(Clone, Debug)]
pub struct FaceProbe {
    buffer: wgpu::Buffer,
    /// Set by wgpu once the buffer is mapped, or has failed to be.
    mapped: Arc<OnceLock<Result<(), wgpu::BufferAsyncError>>>,
}

impl FaceProbe {
    /// Starts reading the result back, after the work submitted so far.
    pub fn start(&self) {
        let mapped = self.mapped.clone();
        self.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                _ = mapped.set(result);
            });
    }

    /// The result once it is back, without waiting for it.
    pub fn poll(&self, device: &wgpu::Device) -> Option<Result<FaceReport, ReadbackError>> {
        if self.mapped.get().is_none()
            && let Err(error) = device.poll(wgpu::PollType::Poll)
        {
            return Some(Err(ReadbackError::Poll(error)));
        }
        match self.mapped.get()? {
            Ok(()) => {}
            Err(error) => return Some(Err(ReadbackError::Map(error.clone()))),
        }
        let report = {
            let view = match self.buffer.slice(..).get_mapped_range() {
                Ok(view) => view,
                Err(error) => return Some(Err(ReadbackError::View(error))),
            };
            let keys: &[u32] = bytemuck::cast_slice(&view);
            let solid_max = UVec3::from_slice(&keys[9..12]);
            FaceReport {
                lowest: std::array::from_fn(|face| from_key(!keys[face])),
                solid: (solid_max.x != 0).then(|| (!UVec3::from_slice(&keys[6..9]), solid_max)),
            }
        };
        self.buffer.unmap();
        Some(Ok(report))
    }

    /// Waits for the result. For tests and tools that block.
    pub fn wait(&self, device: &wgpu::Device) -> Result<FaceReport, ReadbackError> {
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(ReadbackError::Poll)?;
        self.poll(device)
            .expect("the GPU has finished, so the buffer is mapped")
    }
}

/// The float whose `order_key` in `faces.wesl` is `key`. A face with no voxels, whose key
/// is all ones, gives infinity.
fn from_key(key: u32) -> f32 {
    if key == u32::MAX {
        return f32::INFINITY;
    }
    let bits = if key & 0x8000_0000 != 0 {
        key & 0x7fff_ffff
    } else {
        !key
    };
    f32::from_bits(bits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaders::tests::binding_size;

    /// `order_key` in `faces.wesl`.
    fn order_key(value: f32) -> u32 {
        let bits = value.to_bits();
        if bits & 0x8000_0000 != 0 {
            !bits
        } else {
            bits | 0x8000_0000
        }
    }

    #[test]
    fn keys_sort_as_the_floats_do_and_come_back() {
        let values = [-3.5, -1.0, -0.0, 0.0, 1e-6, 2.0, 7.25];
        for pair in values.windows(2) {
            assert!(order_key(pair[0]) <= order_key(pair[1]), "{pair:?}");
        }
        for value in values {
            assert_eq!(from_key(order_key(value)), value);
        }
        // A face nothing was written to: cleared to zero, complemented.
        assert_eq!(from_key(!0), f32::INFINITY);
    }

    #[test]
    fn kernel_validates_and_matches_uploaded_layouts() {
        let module = shaders::compile(shaders::FACES).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            binding_size(&module, "grid") as usize,
            size_of::<GpuSdfGrid>()
        );
    }
}

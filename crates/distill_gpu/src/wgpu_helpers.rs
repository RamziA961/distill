//! Short ways to make the wgpu objects distill's compute passes are built from, each with
//! the settings they all share.

use wgpu::util::DeviceExt;

use crate::{format::SDF_FORMAT, shaders::Compiled};

/// A shader module of `compiled`.
///
/// A browser takes only WGSL, and wgpu writes a module out as it, failing on an override whose
/// default is worked out from others: so a browser is given the text the module was read from.
/// Elsewhere the module saves wgpu reading the text again.
pub(crate) fn shader(device: &wgpu::Device, label: &str, compiled: Compiled) -> wgpu::ShaderModule {
    let source = if cfg!(target_arch = "wasm32") {
        wgpu::ShaderSource::Wgsl(compiled.wgsl.into())
    } else {
        wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(compiled.module))
    };
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source,
    })
}

/// What a compute shader binds at `binding`.
fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    }
}

fn buffer_entry(binding: u32, ty: wgpu::BufferBindingType) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
    )
}

/// A storage buffer the shader reads.
pub(crate) fn read(binding: u32) -> wgpu::BindGroupLayoutEntry {
    buffer_entry(
        binding,
        wgpu::BufferBindingType::Storage { read_only: true },
    )
}

/// A storage buffer the shader reads and writes.
pub(crate) fn read_write(binding: u32) -> wgpu::BindGroupLayoutEntry {
    buffer_entry(
        binding,
        wgpu::BufferBindingType::Storage { read_only: false },
    )
}

pub(crate) fn uniform(binding: u32) -> wgpu::BindGroupLayoutEntry {
    buffer_entry(binding, wgpu::BufferBindingType::Uniform)
}

/// A pool of bricks the shader reads or samples.
pub(crate) fn read_pool(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        },
    )
}

/// A pool of bricks the shader writes.
pub(crate) fn write_pool(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: SDF_FORMAT,
            view_dimension: wgpu::TextureViewDimension::D3,
        },
    )
}

/// A 2D texture of `u32` that the shader reads.
pub(crate) fn read_words(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Uint,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    )
}

/// A 2D texture of `u32` that the shader writes.
pub(crate) fn write_words(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::R32Uint,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
    )
}

/// A 2D texture with room for `count` values of `u32`, all 0. It is as wide as `device` allows, and
/// meant to be filled row by row.
pub(crate) fn words_texture(device: &wgpu::Device, label: &str, count: u64) -> wgpu::TextureView {
    let most = device.limits().max_texture_dimension_2d;
    let width = count.clamp(1, u64::from(most)) as u32;
    let mut usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
    // This makes browsers clear it on the GPU, which is faster. See `Pool::new` in `sparse.rs`.
    if cfg!(target_arch = "wasm32") {
        usage |= wgpu::TextureUsages::RENDER_ATTACHMENT;
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height: count.div_ceil(u64::from(width)).max(1) as u32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Uint,
        usage,
        view_formats: &[],
    });
    texture.create_view(&Default::default())
}

/// What samples a pool of bricks.
pub(crate) fn sampler(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
    )
}

pub(crate) fn group_layout(
    device: &wgpu::Device,
    label: &str,
    entries: &[wgpu::BindGroupLayoutEntry],
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries,
    })
}

/// A bind group of `entries`, each at its binding.
pub(crate) fn group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    entries: &[(u32, wgpu::BindingResource)],
) -> wgpu::BindGroup {
    let entries: Vec<_> = entries
        .iter()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: *binding,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &entries,
    })
}

/// A bind group of whole `buffers`, each at its binding.
pub(crate) fn buffer_group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    buffers: &[(u32, &wgpu::Buffer)],
) -> wgpu::BindGroup {
    let entries: Vec<_> = buffers
        .iter()
        .map(|&(binding, buffer)| (binding, buffer.as_entire_binding()))
        .collect();
    group(device, label, layout, &entries)
}

/// The layout of a pipeline binding `groups`, by index, `None` for one it does not use.
pub(crate) fn pipeline_layout(
    device: &wgpu::Device,
    label: &str,
    groups: &[Option<&wgpu::BindGroupLayout>],
) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: groups,
        immediate_size: 0,
    })
}

/// The pipeline running `entry_point` of `shader`, named after it, with `constants` for its
/// overrides.
pub(crate) fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    entry_point: &str,
    constants: &[(&str, f64)],
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry_point),
        layout: Some(layout),
        module: shader,
        entry_point: Some(entry_point),
        compilation_options: wgpu::PipelineCompilationOptions {
            constants,
            ..Default::default()
        },
        cache: None,
    })
}

/// The most workgroups a dispatch has along an axis, as WebGPU's default limits allow.
const MAX_WORKGROUPS: u32 = 65_535;

/// At least `count` workgroups, spread over x and y if there are too many for x alone.
pub(crate) fn workgroups(count: u32) -> glam::UVec3 {
    glam::UVec3::new(count.min(MAX_WORKGROUPS), count.div_ceil(MAX_WORKGROUPS), 1)
}

/// Dispatches enough workgroups of `size`³ points to cover `n`.
pub(crate) fn dispatch_over(pass: &mut wgpu::ComputePass, size: u32, n: glam::UVec3) {
    let groups = n.map(|n| n.div_ceil(size));
    pass.dispatch_workgroups(groups.x, groups.y, groups.z);
}

/// A buffer of `bytes`, zeroed.
pub(crate) fn buffer(
    device: &wgpu::Device,
    label: &str,
    bytes: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes,
        usage,
        mapped_at_creation: false,
    })
}

/// A buffer of `bytes` to copy into and read back from.
pub(crate) fn readback_buffer(device: &wgpu::Device, label: &str, bytes: u64) -> wgpu::Buffer {
    buffer(
        device,
        label,
        bytes,
        wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
    )
}

/// A buffer holding `contents`.
pub(crate) fn filled_buffer(
    device: &wgpu::Device,
    label: &str,
    contents: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents,
        usage,
    })
}

/// A uniform buffer holding `value`.
pub(crate) fn uniform_buffer(
    device: &wgpu::Device,
    label: &str,
    value: &impl bytemuck::NoUninit,
) -> wgpu::Buffer {
    filled_buffer(
        device,
        label,
        bytemuck::bytes_of(value),
        wgpu::BufferUsages::UNIFORM,
    )
}

//! Short ways to create the wgpu objects that distill's compute passes need, with the settings
//! that they all share.

use distill_script::shaders::Compiled;
use wgpu::util::DeviceExt;

use crate::format::SDF_FORMAT;

/// Creates a shader module from `compiled`.
///
/// Browsers only accept WGSL. wgpu can write a module out as WGSL, but this fails if an
/// override's default is worked out from other overrides. A browser is therefore given the text
/// that the module was read from. Elsewhere, wgpu is given the module, so that it does not have
/// to read the text again.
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

/// A binding of a compute shader, at `binding`.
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

/// A storage buffer that the shader reads.
pub(crate) fn read(binding: u32) -> wgpu::BindGroupLayoutEntry {
    buffer_entry(
        binding,
        wgpu::BufferBindingType::Storage { read_only: true },
    )
}

/// A storage buffer that the shader reads and writes.
pub(crate) fn read_write(binding: u32) -> wgpu::BindGroupLayoutEntry {
    buffer_entry(
        binding,
        wgpu::BufferBindingType::Storage { read_only: false },
    )
}

pub(crate) fn uniform(binding: u32) -> wgpu::BindGroupLayoutEntry {
    buffer_entry(binding, wgpu::BufferBindingType::Uniform)
}

/// A pool of bricks that the shader reads or samples.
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

/// A pool of bricks that the shader writes.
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

/// A 2D texture with room for `count` values of `u32`, all 0. It is as wide as `device` allows,
/// and meant to be filled row by row.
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

/// The sampler for a pool of bricks.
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

/// A bind group with `entries`, each at its binding.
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

/// A bind group with `buffers`, each bound whole at its binding.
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

/// The layout of a pipeline that uses `groups`, given in order of their index. `None` stands for
/// an index that it does not use.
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

/// The pipeline that runs `entry_point` of `shader`, with `constants` for its overrides. It is
/// labelled with the entry point's name.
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

/// The most workgroups that a dispatch can have along an axis, under WebGPU's default limits.
const MAX_WORKGROUPS: u32 = 65_535;

/// At least `count` workgroups. If there are too many for x alone, they are spread over x and y.
pub(crate) fn workgroups(count: u32) -> glam::UVec3 {
    glam::UVec3::new(count.min(MAX_WORKGROUPS), count.div_ceil(MAX_WORKGROUPS), 1)
}

/// Dispatches enough workgroups of `size`³ points to cover `n`.
pub(crate) fn dispatch_over(pass: &mut wgpu::ComputePass, size: u32, n: glam::UVec3) {
    let groups = n.map(|n| n.div_ceil(size));
    pass.dispatch_workgroups(groups.x, groups.y, groups.z);
}

/// A buffer of `bytes`, filled with zeros.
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

/// A buffer of `bytes` that data can be copied into and read back from.
pub(crate) fn readback_buffer(device: &wgpu::Device, label: &str, bytes: u64) -> wgpu::Buffer {
    buffer(
        device,
        label,
        bytes,
        wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
    )
}

/// A buffer that holds `contents`.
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

/// A uniform buffer that holds `value`.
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

//! Runs distill_gpu's passes on a GPU.
//!
//! Built only with the `gpu-tests` feature (`mise run test-gpu`), and fails without a GPU.
//! CI has no GPU, so these run only locally.

mod faces;
mod readback;
mod scripts;
mod steepness;
mod voxelize;

use distill_core::SdfGrid;
use glam::UVec3;

fn gpu() -> (wgpu::Device, wgpu::Queue) {
    let adapter = adapter();
    // Half-float storage textures, as the app's device has from Bevy, and timestamps where
    // the adapter has them, as the app's device does.
    device(
        &adapter,
        wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
            | adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
    )
}

fn adapter() -> wgpu::Adapter {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = futures_lite::future::block_on(
        instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
    )
    .unwrap_or_else(|error| panic!("no GPU adapter: {error}"));
    eprintln!("Using {:?}", adapter.get_info());
    adapter
}

fn device(adapter: &wgpu::Adapter, features: wgpu::Features) -> (wgpu::Device, wgpu::Queue) {
    let descriptor = wgpu::DeviceDescriptor {
        required_features: features,
        ..Default::default()
    };
    futures_lite::future::block_on(adapter.request_device(&descriptor))
        .expect("the adapter gives a device with default limits")
}

/// Every voxel of `grid`, in [`SdfGrid::linear_index`] order.
fn voxels(grid: &SdfGrid) -> impl Iterator<Item = UVec3> + '_ {
    grid.indices()
}

/// Writes `values`, in model units and [`SdfGrid::linear_index`] order, to `texture`, an
/// SDF texture for `grid` that allows copying to.
fn write_sdf(queue: &wgpu::Queue, texture: &wgpu::Texture, grid: &SdfGrid, values: &[f32]) {
    let n = grid.resolution;
    queue.write_texture(
        texture.as_image_copy(),
        &distill_gpu::sdf_texels(grid, values),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(n.x * distill_gpu::SDF_TEXEL_BYTES),
            rows_per_image: Some(n.y),
        },
        texture.size(),
    );
}

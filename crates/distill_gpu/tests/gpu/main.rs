//! Runs distill_gpu's passes on a GPU.
//!
//! Built only with the `gpu-tests` feature (`mise run test-gpu`), and fails without a GPU.
//! CI has no GPU, so these run only locally.

mod bands;
mod extent;
mod faces;
mod readback;
mod reads;
mod scripts;
mod steepness;
mod true_distances;
mod voxelize;

use distill_core::SdfGrid;
use distill_gpu::StepWork;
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

/// Records all of `work` at once.
fn record(device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, work: &StepWork) {
    work.record_part(device, encoder, 0..work.items());
}

/// Every voxel of `grid`, in [`SdfGrid::linear_index`] order.
fn voxels(grid: &SdfGrid) -> impl Iterator<Item = UVec3> + '_ {
    grid.indices()
}

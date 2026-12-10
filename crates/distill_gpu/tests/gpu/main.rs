//! Runs distill_gpu's passes on a GPU.
//!
//! Without a GPU these tests print a note and pass, unless DISTILL_REQUIRE_GPU is set. CI
//! has no GPU, so they run only locally.

mod readback;
mod scripts;
mod voxelize;

use distill_core::SdfGrid;
use glam::UVec3;

fn gpu() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = futures_lite::future::block_on(
        instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
    );
    let adapter = match adapter {
        Ok(adapter) => adapter,
        Err(error) if std::env::var_os("DISTILL_REQUIRE_GPU").is_none() => {
            eprintln!("No GPU adapter ({error}); skipping.");
            return None;
        }
        Err(error) => panic!("DISTILL_REQUIRE_GPU is set but there is no adapter: {error}"),
    };
    eprintln!("Using {:?}", adapter.get_info());
    let device =
        futures_lite::future::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("the adapter gives a device with default limits");
    Some(device)
}

/// Every voxel of `grid`, in [`SdfGrid::linear_index`] order.
fn voxels(grid: &SdfGrid) -> impl Iterator<Item = UVec3> + '_ {
    let n = grid.resolution;
    (0..n).flat_map(move |z| (0..n).flat_map(move |y| (0..n).map(move |x| UVec3::new(x, y, z))))
}

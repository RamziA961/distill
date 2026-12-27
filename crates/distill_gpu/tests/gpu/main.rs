//! Runs distill_gpu's passes on a GPU.
//!
//! These tests are only built with the `gpu-tests` feature (`mise run test-gpu`), and fail
//! without a GPU. CI has no GPU, so they only run locally.

mod bands;
mod examples;
mod extent;
mod faces;
mod patterns;
mod readback;
mod reads;
mod remove_crumbs;
mod scripts;
mod steepness;
mod true_distances;
mod voxelize;

use distill_core::{SdfGrid, SparseField};
use distill_gpu::{
    Band, Banded, SDF_FEATURE, Script, ScriptStep, SparseSdf, StepRunner, StepWork, read_sparse,
};
use glam::UVec3;

fn gpu() -> (wgpu::Device, wgpu::Queue) {
    let adapter = adapter();
    // The features that SDF textures need, which Bevy also gives the app's device. As in the
    // app, timestamps are used if the adapter has them.
    device(
        &adapter,
        SDF_FEATURE | adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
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

/// The field that `script` makes on `grid`, followed by what the work planned by `then` makes of
/// it. Each field holds the matching one of `bands`.
fn script_then(
    grid: &SdfGrid,
    script: &str,
    bands: [Band; 2],
    then: impl FnOnce(&wgpu::Device, &StepRunner, Banded, Banded) -> StepWork,
) -> [SparseField; 2] {
    let (device, queue) = gpu();
    let runner = StepRunner::new(&device).unwrap_or_else(|e| panic!("{e}"));
    let script = Script::compile(script).unwrap_or_else(|e| panic!("{e}"));
    let step = ScriptStep::new(&device, &runner, &script, script.values(&[]).unwrap())
        .unless_refused()
        .unwrap_or_else(|e| panic!("{e}"));
    // Make room for a brick in every cell, so that the pool never runs out.
    let cells = grid.resolution.map(|n| n.div_ceil(distill_core::BRICK));
    let [blank, one, other] =
        [(); 3].map(|()| SparseSdf::new(&device, grid, cells.element_product()).unwrap());
    let (input, output) = (one.banded(bands[0]), other.banded(bands[1]));
    let mut encoder = device.create_command_encoder(&Default::default());
    let blank = blank.banded(Band::EVERYWHERE);
    let first = runner.work(&device, &step, blank, input);
    record(&device, &mut encoder, &first);
    let second = then(&device, &runner, input, output);
    record(&device, &mut encoder, &second);
    queue.submit([encoder.finish()]);
    [&one, &other].map(|field| read_sparse(&device, &queue, field).unwrap())
}

/// Every voxel of `grid`, in [`SdfGrid::linear_index`] order.
fn voxels(grid: &SdfGrid) -> impl Iterator<Item = UVec3> + '_ {
    grid.indices()
}

//! Runs distill_gpu's passes on a GPU.
//!
//! These tests are only built with the `gpu-tests` feature (`mise run test-gpu`), and fail
//! without a GPU. CI runs most of them on a software GPU driver.

mod card;
mod exact;
mod examples;
mod field;
mod modules;
mod patterns;
mod remove_crumbs;
mod scripts;
mod shapes;
mod true_distances;
mod voxelize;

use distill_core::{Aabb, Field, SdfGrid, SparseField};
use distill_gpu::{
    Band, Banded, SDF_FEATURE, ScriptStep, SparseSdf, StepRunner, StepWork, read_sparse,
};
use distill_script::Script;
use futures_lite::future::block_on;
use glam::{UVec3, Vec3};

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
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        .unwrap_or_else(|error| panic!("no GPU adapter: {error}"));
    eprintln!("Using {:?}", adapter.get_info());
    adapter
}

fn device(adapter: &wgpu::Adapter, features: wgpu::Features) -> (wgpu::Device, wgpu::Queue) {
    let descriptor = wgpu::DeviceDescriptor {
        required_features: features,
        ..Default::default()
    };
    block_on(adapter.request_device(&descriptor))
        .expect("the adapter gives a device with default limits")
}

/// A script that changes nothing.
const UNCHANGED: &str = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }";

/// What `making` makes, such as a pass with its shaders.
fn made<T, E: std::fmt::Display>(making: impl Future<Output = Result<T, E>>) -> T {
    block_on(making).unwrap_or_else(|e| panic!("{e}"))
}

/// The script with this source.
fn compiled(source: &str) -> Script {
    Script::compile(source).unwrap_or_else(|e| panic!("{e}"))
}

/// The grid that [`SdfGrid::fit`] makes for the box from -`half` to `half` along each axis.
fn grid_around(half: f32, resolution: u32, margin: u32) -> SdfGrid {
    let bounds = Aabb::new(Vec3::splat(-half), Vec3::splat(half));
    SdfGrid::fit(&bounds, resolution, margin).unwrap()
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
    let runner = made(StepRunner::new(&device));
    let script = compiled(script);
    let step = block_on(ScriptStep::new(
        &device,
        &runner,
        &script,
        script.values(&[]).unwrap(),
    ))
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

/// `field`, sampled at every voxel of `grid`.
fn sampled(grid: &SdfGrid, field: impl Fn(Vec3) -> f32) -> SparseField {
    let values: Vec<f32> = voxels(grid).map(|v| field(grid.voxel_center(v))).collect();
    SparseField::from_dense(&Field::new(*grid, &values).unwrap())
}

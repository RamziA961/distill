//! Runs distill_bevy's plugins in a headless Bevy app on a real GPU, frame by frame.
//!
//! These tests are only built with the `gpu-tests` feature (`mise run test-gpu`), and fail
//! without a GPU. CI runs most of them on a software GPU driver.

mod blank;
mod drawing;
mod grid;
mod pipelines;
mod reads;
mod scripts;
mod voxelize;
mod work;

use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::{
        RenderPlugin,
        render_resource::{PollType, TextureFormat},
        renderer::{RenderDevice, RenderQueue},
        view::screenshot::{Screenshot, ScreenshotCaptured},
    },
    window::ExitCondition,
    winit::WinitPlugin,
};

use distill_bevy::{
    BvhTargetMarker, DistillPlugins, FieldAt, Pipeline, PipelineStatus, PipelineStep, ScriptSource,
    SdfData, SdfPipeline, SurfaceColor, VoxelResolution, VoxelizeTargetMarker, VoxelizedSdf,
};
use distill_core::{Field, SdfGrid, SparseField};

/// How long a test waits for something before it fails. This is only for a test that would never
/// end. It is a time and not a number of frames, because frames can be short while shaders are
/// still being compiled, which takes long on a slow machine.
const MAX_WAIT: Duration = Duration::from_secs(180);

/// A script that changes nothing.
const UNCHANGED: &str = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }";

/// distill_bevy's plugins, without a window or pipelined rendering. Each `update` therefore runs
/// one frame of the main world and one of the render world. Logs go to stderr if
/// `DISTILL_TEST_LOG` asks for them: see [`log_as_asked`].
fn headless_app() -> App {
    app(false)
}

/// The same as [`headless_app`], but with pipelined rendering, as in the real app. The render
/// world runs on its own thread, one frame behind the main world.
fn pipelined_headless_app() -> App {
    app(true)
}

/// Sends logs to stderr, filtered by `DISTILL_TEST_LOG` in the same way as `RUST_LOG` would.
/// This is set up once for all tests in the binary, because Bevy's `LogPlugin` would set the
/// global subscriber again for each test's app. `RUST_LOG` itself is not used, because
/// `mise.toml` sets it for every command, and tests should stay quiet unless asked.
///
/// The logs are written directly to stderr, which the test harness does not capture. To keep the
/// logs of a test together, run a single test or use `--test-threads=1`, as in
/// `DISTILL_TEST_LOG=distill_bevy=debug cargo test ... -- --test-threads=1`.
fn log_as_asked() {
    use bevy::log::tracing_subscriber::{EnvFilter, fmt};
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Ok(filter) = EnvFilter::try_from_env("DISTILL_TEST_LOG") {
            let _ = fmt()
                .with_env_filter(filter)
                .with_writer(std::io::stderr)
                .try_init();
        }
    });
}

fn app(pipelined: bool) -> App {
    log_as_asked();
    let mut app = App::new();
    let plugins = DefaultPlugins
        .set(WindowPlugin {
            primary_window: None,
            exit_condition: ExitCondition::DontExit,
            ..default()
        })
        // Use the app's assets, for the example scripts.
        .set(AssetPlugin {
            file_path: concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets").into(),
            ..default()
        })
        .set(RenderPlugin {
            synchronous_pipeline_compilation: true,
            ..default()
        })
        .disable::<WinitPlugin>()
        .disable::<bevy::log::LogPlugin>();
    let plugins = if pipelined {
        plugins
    } else {
        plugins.disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>()
    };
    app.add_plugins((plugins, DistillPlugins));
    // The limits in the tests were measured at this resolution. Their probes and the facets of
    // their spheres have sizes in voxels of it.
    app.insert_resource(VoxelResolution(128));
    // A colour by which the tests can recognise the surface.
    app.insert_resource(SurfaceColor(Color::linear_rgb(0.0, 1.0, 0.0)));
    app.finish();
    app.cleanup();
    app
}

/// Runs one frame and waits for the GPU to finish it.
fn update(app: &mut App) {
    app.update();
    app.world()
        .resource::<RenderDevice>()
        .wgpu_device()
        .poll(PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .unwrap();
}

/// Whether `value`, from a voxelized field, is close to `expected`, the true distance. In the
/// band around the surface, bricks sample the mesh, and the value must be right to within a
/// voxel. Past the band, the field is interpolated from the corners of its cells, so the value
/// only has to be on the same side of the surface and right to within a cell.
fn matches_distance(grid: &distill_core::SdfGrid, value: f32, expected: f32) -> bool {
    let h = grid.voxel_size;
    if expected.abs() <= distill_core::BAND_VOXELS * h {
        (value - expected).abs() < h
    } else {
        (value < 0.0) == (expected < 0.0)
            && (value - expected).abs() < distill_core::BRICK as f32 * h
    }
}

/// Runs frames until `done` returns true. Panics with `what` after [`MAX_WAIT`].
fn update_until(app: &mut App, what: &str, mut done: impl FnMut(&mut World) -> bool) {
    let started = Instant::now();
    while started.elapsed() < MAX_WAIT {
        update(app);
        if done(app.world_mut()) {
            return;
        }
    }
    panic!("gave up after {MAX_WAIT:?} waiting for {what}");
}

/// Spawns a sphere to be voxelized. Its centre is part of the mesh, so it is also the centre in
/// the SDF's space.
fn spawn_sphere(app: &mut App, center: Vec3, radius: f32) -> Entity {
    let mesh = Sphere::new(radius)
        .mesh()
        // The sphere needs enough facets. The field follows the flat facets, while the exact
        // sphere and the smooth normals of the reference mesh do not. Here, the facets lie
        // inside the sphere by a few thousandths of a voxel. With 7 subdivisions it was a tenth
        // of a voxel, which was most of the error that the raymarcher's tests measured.
        .ico(40)
        .unwrap()
        .translated_by(center);
    spawn_mesh(app, mesh)
}

/// Spawns `mesh` to be voxelized.
fn spawn_mesh(app: &mut App, mesh: Mesh) -> Entity {
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    app.world_mut()
        .spawn((VoxelizeTargetMarker, BvhTargetMarker, Mesh3d(mesh)))
        .id()
}

/// A square image for a camera to draw into, with `size` pixels on each side.
fn new_image(world: &mut World, size: u32) -> Handle<Image> {
    let mut image = Image::new_target_texture(size, size, TextureFormat::Rgba8UnormSrgb, None);
    image.asset_usage = RenderAssetUsages::RENDER_WORLD;
    world.resource_mut::<Assets<Image>>().add(image)
}

/// Where [`capture`] puts an image.
type Slot = Arc<Mutex<Option<Image>>>;

/// Asks for a copy of `image` once this frame has been drawn. The copy is put into `slot`.
fn capture(world: &mut World, image: &Handle<Image>, slot: &Slot) {
    let slot = slot.clone();
    world
        .spawn(Screenshot::image(image.clone()))
        .observe(move |event: On<ScreenshotCaptured>| {
            *slot.lock().unwrap() = Some(event.image.clone());
        });
}

fn is_computed(world: &World, entity: Entity) -> bool {
    world
        .get::<SdfData>(entity)
        .is_some_and(SdfData::is_computed)
}

/// Copies an entity's computed SDF back to the CPU.
fn read_back(world: &World, entity: Entity) -> Vec<f32> {
    read_back_at(world, entity, FieldAt::Result)
}

/// Copies an entity's field `at` back to the CPU, and returns its value at every voxel.
fn read_back_at(world: &World, entity: Entity, at: FieldAt) -> Vec<f32> {
    try_read_back_at(world, entity, at).expect("the field is computed and whole")
}

/// Copies an entity's field `at` back to the CPU, and returns its value at every voxel. Returns
/// `None` if [`try_read_sparse_at`] does.
fn try_read_back_at(world: &World, entity: Entity, at: FieldAt) -> Option<Vec<f32>> {
    let read = try_read_sparse_at(world, entity, at)?;
    let field = Field::sparse(&read);
    let layers = |z| {
        layers(&field.grid, z)
            .map(|index| field.at(index))
            .collect()
    };
    let parts: Vec<Vec<f32>> = on_every_core(&field.grid, layers);
    Some(parts.concat())
}

/// Copies an entity's field `at` back to the CPU. Returns `None` while the mesh is being
/// voxelized again, or while a run is being repeated because it ran out of bricks or leaked past
/// them.
fn try_read_sparse_at(world: &World, entity: Entity, at: FieldAt) -> Option<SparseField> {
    let read = world.get::<SdfData>(entity).unwrap().read_back_at(
        at,
        world.resource::<RenderDevice>(),
        world.resource::<RenderQueue>(),
    )?;
    match read {
        Err(distill_gpu::ReadbackError::NotWhole) => None,
        read => Some(read.unwrap()),
    }
}

/// Grows the shape by `amount`, which is 0.25 by default.
const OFFSET: &str = "
    override amount: f32 = 0.25;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }
";

fn add_script(app: &mut App, text: &str) -> Handle<ScriptSource> {
    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .add(ScriptSource::new(text))
}

/// A step that runs a script of its own: `text`, with `values` written into it.
fn step_with(app: &mut App, text: &str, values: &[(&str, f64)]) -> PipelineStep {
    PipelineStep::new(add_script(app, &with_values(text, values)))
}

fn with_values(text: &str, values: &[(&str, f64)]) -> String {
    values.iter().fold(text.to_string(), |text, (name, value)| {
        distill_script::set_value(&text, &default(), None, name, *value).unwrap()
    })
}

/// Writes `values` into the script of the step number `step` of `pipeline`, as the editor does.
fn set_values(app: &mut App, pipeline: &Handle<Pipeline>, step: usize, values: &[(&str, f64)]) {
    edit_script(app, pipeline, step, |text| with_values(text, values));
}

/// Removes the value of `amount`, 0.25, from the script of the step number `step`, so that the
/// step cannot run.
fn take_amount_out(app: &mut App, pipeline: &Handle<Pipeline>, step: usize) {
    edit_script(app, pipeline, step, |text| text.replace(" = 0.25", ""));
}

fn edit_script(
    app: &mut App,
    pipeline: &Handle<Pipeline>,
    step: usize,
    edit: impl FnOnce(&str) -> String,
) {
    let world = app.world_mut();
    let pipeline = world.resource::<Assets<Pipeline>>().get(pipeline).unwrap();
    let script = pipeline.steps[step].script().unwrap().clone();
    let mut sources = world.resource_mut::<Assets<ScriptSource>>();
    let mut source = sources.get_mut(&script).unwrap();
    source.text = edit(&source.text);
}

fn add_pipeline(app: &mut App, steps: Vec<PipelineStep>) -> Handle<Pipeline> {
    app.world_mut()
        .resource_mut::<Assets<Pipeline>>()
        .add(Pipeline { steps })
}

/// Edits the pipeline in place, as the editor does.
fn edit_pipeline(app: &mut App, pipeline: &Handle<Pipeline>, edit: impl FnOnce(&mut Pipeline)) {
    edit(
        &mut app
            .world_mut()
            .resource_mut::<Assets<Pipeline>>()
            .get_mut(pipeline)
            .unwrap(),
    );
}

/// A sphere that runs `pipeline`, once it has been computed.
fn piped_sphere(app: &mut App, pipeline: SdfPipeline) -> Entity {
    let piped = spawn_sphere(app, Vec3::ZERO, 1.0);
    app.world_mut().entity_mut(piped).insert(pipeline);
    update_until(app, "the sphere's steps to settle", |world| {
        is_computed(world, piped)
            && world
                .get::<PipelineStatus>(piped)
                .is_some_and(PipelineStatus::is_settled)
    });
    piped
}

fn settle(app: &mut App, entity: Entity, what: &str) {
    update_until(app, what, |world| {
        world
            .get::<PipelineStatus>(entity)
            .is_some_and(PipelineStatus::is_settled)
    });
}

/// Waits until `entity`'s pipeline settles, as [`settle`] does. Returns every grid that its mesh
/// was voxelized on, in order.
fn settle_counting_grids(app: &mut App, entity: Entity, what: &str) -> Vec<SdfGrid> {
    let mut grids: Vec<SdfGrid> = Vec::new();
    update_until(app, what, |world| {
        if let Some(voxelized) = world.get::<VoxelizedSdf>(entity)
            && grids.last() != Some(&voxelized.grid)
        {
            grids.push(voxelized.grid);
        }
        world
            .get::<PipelineStatus>(entity)
            .is_some_and(PipelineStatus::is_settled)
    });
    grids
}

fn status(world: &World, entity: Entity) -> &PipelineStatus {
    world.get::<PipelineStatus>(entity).unwrap()
}

/// Whether the SDF of `piped` is its voxelized mesh minus `amount` at every voxel. This is
/// checked in every frame until it is true, so it stops at the first voxel that does not match.
fn is_offset(world: &World, piped: Entity, amount: f32) -> bool {
    let read = |at| try_read_sparse_at(world, piped, at);
    let Some((plain, piped)) = read(FieldAt::Source).zip(read(FieldAt::Result)) else {
        return false;
    };
    let (plain, piped) = (Field::sparse(&plain), Field::sparse(&piped));
    plain.grid.resolution == piped.grid.resolution
        && on_every_core(&plain.grid, |z| {
            layers(&plain.grid, z)
                .all(|index| offset_by(&piped.grid, plain.at(index), amount, piped.at(index)))
        })
        .into_iter()
        .all(|same| same)
}

/// Calls `each` for the layers of `grid` along z, divided between the CPU's cores, and returns
/// the results in order. Fields have millions of voxels, and the tests read many of them.
fn on_every_core<T: Send>(grid: &SdfGrid, each: impl Fn(Range<u32>) -> T + Sync) -> Vec<T> {
    let depth = grid.resolution.z;
    let cores = std::thread::available_parallelism().map_or(1, |cores| cores.get() as u32);
    let share = depth.div_ceil(cores).max(1);
    std::thread::scope(|scope| {
        let each = &each;
        let parts: Vec<_> = (0..depth)
            .step_by(share as usize)
            .map(|start| scope.spawn(move || each(start..(start + share).min(depth))))
            .collect();
        (parts.into_iter())
            .map(|part| part.join().unwrap())
            .collect()
    })
}

/// The voxels in the layers `z` of `grid`, in its storage order.
fn layers(grid: &SdfGrid, z: Range<u32>) -> impl Iterator<Item = UVec3> {
    let n = grid.resolution;
    z.flat_map(move |z| (0..n.y).flat_map(move |y| (0..n.x).map(move |x| UVec3::new(x, y, z))))
}

/// [`layers`] visits the voxels in the same order as the grid's own indices.
#[test]
fn layers_are_in_storage_order() {
    let grid = SdfGrid {
        min: Vec3::ZERO,
        voxel_size: 1.0,
        resolution: UVec3::new(3, 4, 21),
    };
    let parts: Vec<Vec<UVec3>> = on_every_core(&grid, |z| layers(&grid, z).collect());
    assert_eq!(parts.concat(), grid.indices().collect::<Vec<_>>());
}

fn assert_offset(world: &World, piped: Entity, amount: f32) {
    let grid = world.get::<SdfData>(piped).unwrap().grid;
    let plain = read_back_at(world, piped, FieldAt::Source);
    let piped = read_back(world, piped);
    assert_eq!(plain.len(), piped.len());
    for (i, (p, s)) in plain.iter().zip(&piped).enumerate() {
        assert!(
            offset_by(&grid, *p, amount, *s),
            "voxel {i}: {s}, expected {p} - {amount}"
        );
    }
}

/// Whether `s` is `p` minus `amount`, considering how fields on `grid` store them.
///
/// Within the band around the surface, bricks hold both values. Each step rounds its values to
/// half floats, which changes them by up to 1/2048. Two steps that together offset `p` by
/// `amount` can therefore be wrong by up to 1/1024 of the sum of `p`'s size and `amount`. If `p`
/// lies past the band, a step in between may have read an interpolated value, so the result only
/// has to be right to within a voxel. Past the band, a field is interpolated from the corners of
/// its cells, so it only has to be on the same side and right to within a cell.
fn offset_by(grid: &distill_core::SdfGrid, p: f32, amount: f32, s: f32) -> bool {
    let h = grid.voxel_size;
    let band = distill_core::BAND_VOXELS * h;
    let expected = p - amount;
    let rounding = (p.abs() + amount.abs()) / 1024.0;
    if expected.abs() > band + rounding {
        let cell = distill_core::BRICK as f32 * h;
        return (s < 0.0) == (expected < 0.0) && (s - expected).abs() <= cell;
    }
    let interpolated = if p.abs() > band { h } else { 0.0 };
    (expected - s).abs() <= rounding + interpolated
}

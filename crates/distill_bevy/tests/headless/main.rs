//! Runs distill_bevy's plugins in a headless Bevy app on a real GPU, frame by frame.
//!
//! Built only with the `gpu-tests` feature (`mise run test-gpu`), and fails without a GPU.
//! CI has no GPU, so these run only locally.

mod blank;
mod pipelines;
mod raymarch;
mod reads;
mod room;
mod scripts;
mod section;
mod thin_walls;
mod voxelize;

use std::sync::{Arc, Mutex};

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
    SdfData, SdfPipeline, SurfaceColor, VoxelResolution, VoxelizeTargetMarker,
};

/// Frames to wait for each stage before giving up.
const MAX_FRAMES: u32 = 200;

/// distill_bevy's plugins, without a window or pipelined rendering, so each `update` runs
/// one main-world and one render-world frame. Logs go to stderr as `DISTILL_TEST_LOG`
/// asks: see [`log_as_asked`].
fn headless_app() -> App {
    app(false)
}

/// [`headless_app`] with pipelined rendering, as the window has it: the render world runs
/// on its own thread, a frame behind the main world.
fn pipelined_headless_app() -> App {
    app(true)
}

/// Sends logs to stderr, filtered by `DISTILL_TEST_LOG` as `RUST_LOG` would filter them,
/// once for every test in the binary: Bevy's `LogPlugin` would set the global subscriber
/// again for each test's app. Not `RUST_LOG`, which `mise.toml` sets for every command, so
/// tests stay quiet unless asked. Written to stderr directly, which the test harness does
/// not capture: run one test, or with `--test-threads=1`, to keep a test's logs together,
/// as in `DISTILL_TEST_LOG=distill_bevy=debug cargo test ... -- --test-threads=1`.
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
        // The app's assets, for the example scripts.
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
    // The resolution the tests' limits were measured at: their probes and the facets of
    // their spheres are sized in voxels of it.
    app.insert_resource(VoxelResolution(128));
    // A colour the tests can tell the surface by.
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

/// Whether `value`, voxelized, is close to `expected`, the true distance: within a voxel in
/// the band about the surface, where bricks sample the mesh, and past it on the same side
/// and within a cell, where the field is a cell's corners interpolated.
fn matches_distance(grid: &distill_core::SdfGrid, value: f32, expected: f32) -> bool {
    let h = grid.voxel_size;
    if expected.abs() <= distill_core::sparse::BAND_VOXELS * h {
        (value - expected).abs() < h
    } else {
        (value < 0.0) == (expected < 0.0)
            && (value - expected).abs() < distill_core::BRICK as f32 * h
    }
}

/// Updates until `done` holds, panicking with `what` after [`MAX_FRAMES`].
fn update_until(app: &mut App, what: &str, mut done: impl FnMut(&mut World) -> bool) {
    for _ in 0..MAX_FRAMES {
        update(app);
        if done(app.world_mut()) {
            return;
        }
    }
    panic!("gave up after {MAX_FRAMES} frames waiting for {what}");
}

/// Spawns a sphere to be voxelized. Its centre is baked into the mesh, so it is also the
/// centre in the SDF's space.
fn spawn_sphere(app: &mut App, center: Vec3, radius: f32) -> Entity {
    let mesh = Sphere::new(radius)
        .mesh()
        // Fine enough that its flat facets, which the field follows and the analytic sphere
        // and the reference mesh's smooth normals do not, sag inside the sphere by a few
        // thousandths of a voxel. At 7 subdivisions they sagged a tenth of a voxel, which was
        // most of what the raymarcher's tests measured.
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

/// A square image for a camera to draw into, `size` pixels a side.
fn new_image(world: &mut World, size: u32) -> Handle<Image> {
    let mut image = Image::new_target_texture(size, size, TextureFormat::Rgba8UnormSrgb, None);
    image.asset_usage = RenderAssetUsages::RENDER_WORLD;
    world.resource_mut::<Assets<Image>>().add(image)
}

/// Where [`capture`] delivers an image.
type Slot = Arc<Mutex<Option<Image>>>;

/// Asks for a copy of `image` once this frame is drawn, delivered into `slot`.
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

/// Copies an entity's field `at` back to the CPU, as its value at every voxel.
fn read_back_at(world: &World, entity: Entity, at: FieldAt) -> Vec<f32> {
    try_read_back_at(world, entity, at).expect("the field is computed and whole")
}

/// Copies an entity's field `at` back to the CPU, as its value at every voxel; `None` while
/// its mesh is voxelized again, or a run that ran out of bricks, or leaked past them, is
/// still being done again.
fn try_read_back_at(world: &World, entity: Entity, at: FieldAt) -> Option<Vec<f32>> {
    let read = world.get::<SdfData>(entity).unwrap().read_back_at(
        at,
        world.resource::<RenderDevice>(),
        world.resource::<RenderQueue>(),
    )?;
    let read = match read {
        Err(distill_gpu::ReadbackError::NotWhole) => return None,
        read => read.unwrap(),
    };
    let field = distill_core::Field::sparse(&read);
    Some(field.grid.indices().map(|index| field.at(index)).collect())
}

/// Grows the shape by `amount`, 0.25 unless set.
const OFFSET: &str = "
    override amount: f32 = 0.25;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }
";

fn add_script(app: &mut App, text: &str) -> Handle<ScriptSource> {
    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .add(ScriptSource::new(text))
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

/// A sphere running `pipeline`, computed.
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

/// Whether the piped SDF is the voxelized mesh it started from minus `amount` at every
/// voxel.
fn is_offset(world: &World, piped: Entity, amount: f32) -> bool {
    let grid = world.get::<SdfData>(piped).unwrap().grid;
    let Some(plain) = try_read_back_at(world, piped, FieldAt::Source) else {
        return false;
    };
    let Some(piped) = try_read_back_at(world, piped, FieldAt::Result) else {
        return false;
    };
    plain.len() == piped.len()
        && plain
            .iter()
            .zip(&piped)
            .all(|(&p, &s)| offset_by(&grid, p, amount, s))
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

/// Whether `s` is `p` less `amount`, as fields on `grid` store them. Within the band about
/// the surface, where bricks hold them, each step rounds its values to half floats, by up
/// to 1/2048 of each, so two steps that offset `p` by `amount` between them can be out by
/// up to 1/1024 of `p`'s size and `amount` together; within a voxel where `p` lies past the
/// band, as a step between may have read its input where that was interpolated. Past the
/// band, where a field is its cells' corners interpolated, on the same side and within a
/// cell.
fn offset_by(grid: &distill_core::SdfGrid, p: f32, amount: f32, s: f32) -> bool {
    let h = grid.voxel_size;
    let band = distill_core::sparse::BAND_VOXELS * h;
    let expected = p - amount;
    let rounding = (p.abs() + amount.abs()) / 1024.0;
    if expected.abs() > band + rounding {
        let cell = distill_core::BRICK as f32 * h;
        return (s < 0.0) == (expected < 0.0) && (s - expected).abs() <= cell;
    }
    let interpolated = if p.abs() > band { h } else { 0.0 };
    (expected - s).abs() <= rounding + interpolated
}

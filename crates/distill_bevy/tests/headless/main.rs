//! Runs distill_bevy's plugins in a headless Bevy app on a real GPU, frame by frame.
//!
//! Without a GPU these tests print a note and pass, unless DISTILL_REQUIRE_GPU is set. CI
//! has no GPU, so they run only locally.

mod pipelines;
mod raymarch;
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
    BvhTargetMarker, DistillPlugins, FieldAt, Pipeline, PipelineStep, ScriptSource, SdfData,
    SdfPipeline, VoxelResolution, VoxelizeTargetMarker,
};

/// Frames to wait for each stage before giving up.
const MAX_FRAMES: u32 = 200;

/// Whether wgpu finds an adapter. Bevy panics without one, so ask first.
fn has_gpu() -> bool {
    use wgpu::{Instance, InstanceDescriptor, RequestAdapterOptions};

    let instance = Instance::new(InstanceDescriptor::new_without_display_handle_from_env());
    match bevy::tasks::block_on(instance.request_adapter(&RequestAdapterOptions::default())) {
        Ok(_) => true,
        Err(error) if std::env::var_os("DISTILL_REQUIRE_GPU").is_none() => {
            eprintln!("No GPU adapter ({error}); skipping.");
            false
        }
        Err(error) => panic!("DISTILL_REQUIRE_GPU is set but there is no adapter: {error}"),
    }
}

/// distill_bevy's plugins, without a window, logging or pipelined rendering, so
/// each `update` runs one main-world and one render-world frame.
fn headless_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        DefaultPlugins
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
            .disable::<bevy::log::LogPlugin>()
            .disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>(),
        DistillPlugins,
    ));
    // The resolution the tests' limits were measured at: their probes and the facets of
    // their spheres are sized in voxels of it.
    app.insert_resource(VoxelResolution(128));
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

/// Copies an entity's field `at` back to the CPU.
fn read_back_at(world: &World, entity: Entity, at: FieldAt) -> Vec<f32> {
    world
        .get::<SdfData>(entity)
        .unwrap()
        .read_back_at(
            at,
            world.resource::<RenderDevice>(),
            world.resource::<RenderQueue>(),
        )
        .expect("the SDF is computed")
        .unwrap()
}

/// Grows the shape by `amount`, 0.25 unless set, and says so, so the grid leaves room.
const OFFSET: &str = "
    override amount: f32 = 0.25;
    override reach: f32 = amount;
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
    update_until(app, "the sphere to be computed", |world| {
        is_computed(world, piped)
    });
    piped
}

/// Whether the piped SDF is the voxelized mesh it started from minus `amount` at every
/// voxel.
fn is_offset(world: &World, piped: Entity, amount: f32) -> bool {
    let plain = read_back_at(world, piped, FieldAt::Source);
    let piped = read_back(world, piped);
    plain.len() == piped.len()
        && plain
            .iter()
            .zip(&piped)
            .all(|(p, s)| (p - amount - s).abs() <= 1e-5)
}

fn assert_offset(world: &World, piped: Entity, amount: f32) {
    let plain = read_back_at(world, piped, FieldAt::Source);
    let piped = read_back(world, piped);
    assert_eq!(plain.len(), piped.len());
    for (i, (p, s)) in plain.iter().zip(&piped).enumerate() {
        assert!(
            (p - amount - s).abs() <= 1e-5,
            "voxel {i}: {s}, expected {p} - {amount}"
        );
    }
}

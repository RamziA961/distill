//! Runs distill_bevy's plugins in a headless Bevy app on a real GPU, frame by frame.
//!
//! Without a GPU these tests print a note and pass, unless DISTILL_REQUIRE_GPU is set. CI
//! has no GPU, so they run only locally.

mod raymarch;
mod scripts;
mod voxelize;

use bevy::{
    prelude::*,
    render::{
        RenderPlugin,
        render_resource::PollType,
        renderer::{RenderDevice, RenderQueue},
    },
    window::ExitCondition,
    winit::WinitPlugin,
};

use distill_bevy::{BvhTargetMarker, DistillPlugins, SdfData, VoxelizeTargetMarker};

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
        .ico(5)
        .unwrap()
        .translated_by(center);
    let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    app.world_mut()
        .spawn((VoxelizeTargetMarker, BvhTargetMarker, Mesh3d(mesh)))
        .id()
}

fn is_computed(world: &World, entity: Entity) -> bool {
    world
        .get::<SdfData>(entity)
        .is_some_and(SdfData::is_computed)
}

/// Copies an entity's computed SDF back to the CPU.
fn read_back(world: &World, entity: Entity) -> Vec<f32> {
    world
        .get::<SdfData>(entity)
        .unwrap()
        .read_back(
            world.resource::<RenderDevice>(),
            world.resource::<RenderQueue>(),
        )
        .expect("the SDF is computed")
        .unwrap()
}

//! The app: its plugins, window, camera and lights, and the modules that hold the open
//! object, the editor, exports and the control server; or, for a job from the command line,
//! as much of it as runs without a window.

use bevy::{prelude::*, window::PresentMode};
use clap::Parser;
use distill_bevy::DistillPlugins;

use crate::{
    camera::{CameraPlugin, MainCamera, orbit::OrbitCamera},
    launch::{Job, Launch, LaunchCommand},
    object::First,
};

mod camera;
mod command;
mod editor;
mod gpu;
mod headless;
mod job;
mod keymap;
mod launch;
mod lighting;
mod measure;
mod object;
mod output;
mod pace;
#[cfg(feature = "remote")]
mod remote;

fn main() -> AppExit {
    let launch = Launch::parse();
    match launch.command {
        Some(LaunchCommand::Job(job)) if job.object().headless => headless::run(job),
        Some(LaunchCommand::Job(job)) => window(None, Some(job)),
        Some(LaunchCommand::New { size }) => window(Some(First::Blank { size }), None),
        Some(LaunchCommand::Open { file }) => window(Some(First::File(file)), None),
        None => window(None, None),
    }
}

/// Opens the window, on `first` if given, or on the object of `job`, which it carries out.
fn window(first: Option<First>, job: Option<Job>) -> AppExit {
    if !has_display() {
        eprintln!(
            "There is no display to open a window on. `distill export` and `distill measure` \
             do without one with --headless."
        );
        return AppExit::from_code(1);
    }
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(gpu::render_plugin()).set(WindowPlugin {
        primary_window: Some(Window {
            present_mode: present_mode(),
            ..default()
        }),
        // Closing the window asks about unsaved changes first; see `object::window`.
        close_when_requested: false,
        ..default()
    }));
    #[cfg(feature = "distill-dev")]
    app.add_plugins(dev_overlays);

    app.add_plugins((
        DistillPlugins,
        CameraPlugin,
        command::CommandPlugin,
        output::OutputPlugin,
        editor::EditorPlugin,
        keymap::KeymapPlugin,
        object::ObjectPlugin,
        object::ObjectWindowPlugin { first },
    ));
    if let Some(job) = job {
        app.add_plugins(job::JobPlugin { job, exits: false });
    }
    if !no_vsync() {
        app.add_plugins(pace::PacePlugin);
    }
    #[cfg(feature = "remote")]
    app.add_plugins(remote::DistillRemotePlugin);

    app.add_systems(Startup, (spawn_camera, spawn_lights));
    app.run()
}

/// The overlays for working on distill itself: the frame rate, and wireframes.
#[cfg(feature = "distill-dev")]
fn dev_overlays(app: &mut App) {
    use bevy::{
        dev_tools::fps_overlay::FpsOverlayPlugin,
        pbr::wireframe::{WireframeConfig, WireframePlugin},
    };
    app.add_plugins((WireframePlugin::default(), FpsOverlayPlugin::default()))
        .insert_resource(WireframeConfig {
            global: false,
            default_color: Color::BLACK,
            ..default()
        });
}

/// Whether there is a display to open a window on: on Linux, a Wayland or X server, as an app
/// run over SSH or by a build server may have neither.
fn has_display() -> bool {
    !cfg!(target_os = "linux")
        || ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// Whether `DISTILL_NO_VSYNC` is set: every frame is then drawn, as fast as it can be, so
/// the frame time shows what drawing really costs.
fn no_vsync() -> bool {
    std::env::var_os("DISTILL_NO_VSYNC").is_some()
}

/// Frames wait for the display's refresh, unless [`no_vsync`].
fn present_mode() -> PresentMode {
    if no_vsync() {
        PresentMode::AutoNoVsync
    } else {
        PresentMode::AutoVsync
    }
}

/// The camera starts on the +Z side, looking at the origin, where the result is drawn.
fn spawn_camera(mut commands: Commands) {
    let orbit = OrbitCamera::looking_from(Vec3::new(0.0, 5.0, 10.0), Vec3::ZERO);
    commands.spawn((
        Camera3d::default(),
        MainCamera,
        orbit,
        orbit.transform(),
        // Overlays such as the FPS counter go in the 3D view, beside a docked editor rather
        // than under it on the editor's camera.
        #[cfg(feature = "distill-dev")]
        bevy::ui::IsDefaultUiCamera,
    ));
}

/// Lights the model where it stands, its front the most, for every camera but those that
/// bring their own lights.
fn spawn_lights(mut commands: Commands) {
    for light in lighting::studio() {
        commands.spawn(light);
    }
}

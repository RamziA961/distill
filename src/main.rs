//! The app: its plugins, window, camera and lights, and the modules that hold the open
//! object, the editor, exports and the control server; or, asked from the command line, a
//! run of an object's pipeline without a window.

use std::path::PathBuf;

use bevy::{prelude::*, window::PresentMode};
use clap::Parser;
use distill_bevy::DistillPlugins;

use crate::{
    camera::{CameraPlugin, MainCamera, orbit::OrbitCamera},
    launch::Launch,
};

mod camera;
mod command;
mod editor;
mod gpu;
mod headless;
mod keymap;
mod launch;
mod measure;
mod object;
mod output;
mod pace;
#[cfg(feature = "remote")]
mod remote;

fn main() -> AppExit {
    let launch = Launch::parse();
    match launch.command {
        Some(command) => headless::run(command),
        None => window(launch.file),
    }
}

/// Opens the window, on `file` if given.
fn window(file: Option<PathBuf>) -> AppExit {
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
        object::ObjectWindowPlugin { open: file },
    ));
    if !no_vsync() {
        app.add_plugins(pace::PacePlugin);
    }
    #[cfg(feature = "remote")]
    app.add_plugins(remote::DistillRemotePlugin);

    app.add_systems(Startup, (spawn_camera, spawn_light));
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

/// The camera starts on the -X side, looking at the origin, where the result is drawn.
fn spawn_camera(mut commands: Commands) {
    let orbit = OrbitCamera::looking_from(Vec3::new(-10.0, 5.0, 0.0), Vec3::ZERO);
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

fn spawn_light(mut commands: Commands) {
    commands.spawn((PointLight::default(), Transform::from_xyz(0.0, 10.0, 0.0)));
}

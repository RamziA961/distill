//! The distill app: a window in which a list of steps turns a mesh into another model.
//!
//! The other crates do the heavy work. `distill_bevy` computes the model and draws it, and
//! `distill_core` reads and writes the files. The app is what the user sees and works with around
//! that: the open object, the panels, exports, the command line, and the control server for agents.
//!
//! # What happens when something is changed
//!
//! 1. A button, a key, the command line or an agent sends a command, such as "add a step".
//! 2. [`command`] carries it out. It changes the [`object::OpenObject`], and [`object::History`]
//!    records what changed.
//! 3. `distill_bevy` notices that the steps are different, and runs them.
//! 4. Once they have run, the 3D view shows the result, and [`measure`] and [`output`] can read it.
//!
//! # Where to start reading
//!
//! - [`object`] is the open object, which everything else is about.
//! - [`ui`] is all that is drawn in the window, except for the model. Only this file uses it, so
//!   the rest also works without a window.
//! - [`remote`] is how agents use the app, and [`cli`] is the command line.
//!
//! This file puts the parts together, for one of the two ways to run: with a window, or without one
//! for a job from the command line.

use bevy::{prelude::*, window::PresentMode};
use clap::Parser;
use distill_bevy::DistillPlugins;

use crate::{
    cli::{
        headless, job,
        launch::{Job, Launch, LaunchCommand, MeshCommand},
        mesh,
    },
    ui::{
        clipboard, editor, export_panel, keymap, notice,
        object_window::{self, First},
        restore_menu, start,
    },
    view::{
        camera::{CameraPlugin, MainCamera, orbit::OrbitCamera},
        exported_view, lighting, mode, resolution, scene, source_view, triangles,
    },
};

mod action;
mod cli;
mod command;
mod error;
mod files;
mod gpu;
mod lengths;
mod measure;
mod object;
mod output;
mod pace;
mod recovery;
#[cfg(not(target_family = "wasm"))]
mod remote;
mod settings;
mod ui;
#[cfg(test)]
mod ui_tests;
mod view;
mod warnings;

fn main() -> AppExit {
    // In a browser, there is no command line.
    if cfg!(target_family = "wasm") {
        return window(None, None);
    }
    let launch = Launch::parse();
    match launch.command {
        Some(LaunchCommand::Job(job)) if job.object().headless => headless::run(job),
        Some(LaunchCommand::Job(job)) => window(None, Some(job)),
        Some(LaunchCommand::Mesh(MeshCommand::Check { file })) => match mesh::check(&file) {
            Ok(answer) => {
                println!("{answer}");
                AppExit::Success
            }
            Err(problem) => {
                eprintln!("{problem}");
                AppExit::from_code(1)
            }
        },
        Some(LaunchCommand::New { size }) => window(Some(First::Blank { size }), None),
        Some(LaunchCommand::Open { file }) => window(Some(First::File(file)), None),
        #[cfg(not(target_family = "wasm"))]
        Some(LaunchCommand::Mcp) => exit(distill_mcp::serve(remote::library())),
        #[cfg(not(target_family = "wasm"))]
        Some(LaunchCommand::Call {
            window,
            method,
            params,
        }) => exit(distill_mcp::call(window, &method, &params)),
        None => window(None, None),
    }
}

/// What the app exits with after a command that is not run by Bevy.
#[cfg(not(target_family = "wasm"))]
fn exit(code: std::process::ExitCode) -> AppExit {
    match code == std::process::ExitCode::SUCCESS {
        true => AppExit::Success,
        false => AppExit::error(),
    }
}

/// Opens the window, with `first` if given, or with the object of `job`, which is then carried
/// out.
fn window(first: Option<First>, job: Option<Job>) -> AppExit {
    if !has_display() {
        eprintln!(
            "There is no display to open a window on. `distill export` and `distill measure` \
             do without one with --headless."
        );
        return AppExit::from_code(1);
    }
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(gpu::render_plugin())
            .set(window_plugin()),
    );
    #[cfg(target_family = "wasm")]
    app.add_plugins((gpu::say_why_it_stopped, gpu::say_when_it_draws));
    #[cfg(feature = "distill-dev")]
    app.add_plugins(wireframes);
    let is_empty = first.is_none() && job.is_none();
    app.add_plugins((editing(first), gpu::MemoryPlugin));
    if is_empty {
        app.add_plugins(start::StartPlugin);
    }
    match recovery::Place::users() {
        Some(place) => {
            _ = app.add_plugins(recovery::RecoveryPlugin {
                place,
                every: recovery::EVERY,
                offers: job.is_none(),
            })
        }
        None => warn!("There is nowhere to keep copies of unsaved changes in."),
    }
    if let Some(job) = job {
        app.add_plugins(job::JobPlugin { job, exits: false });
    }
    if !no_vsync() {
        app.add_plugins(pace::PacePlugin);
    }
    #[cfg(not(target_family = "wasm"))]
    if std::env::var_os("DISTILL_NO_AGENTS").is_none() {
        app.add_plugins((
            // The status includes how long frames take.
            bevy::diagnostic::FrameTimeDiagnosticsPlugin::default(),
            remote::DistillRemotePlugin::for_user(),
        ));
    }
    match settings::users_place() {
        Some(place) => {
            _ = app.add_plugins((
                settings::SettingsPlugin { place },
                ui::settings::SettingsPagePlugin,
            ))
        }
        None => warn!("There is nowhere to keep the settings in."),
    }

    app.run()
}

/// The app's window.
fn window_plugin() -> WindowPlugin {
    WindowPlugin {
        primary_window: Some(Window {
            present_mode: present_mode(),
            // In a browser, fill the page element that contains the app.
            fit_canvas_to_parent: true,
            ..default()
        }),
        // Closing the window first asks about unsaved changes. See `object::window`.
        close_when_requested: false,
        ..default()
    }
}

/// What the app does in its window, starting with `first` if given.
fn editing(first: Option<First>) -> impl Plugin {
    move |app: &mut App| {
        app.add_plugins((
            DistillPlugins,
            CameraPlugin,
            lighting::LightingPlugin,
            scene::ScenePlugin,
            resolution::ResolutionPlugin,
            (
                mode::ModePlugin,
                triangles::TrianglesPlugin,
                source_view::SourceViewPlugin,
                exported_view::ExportedViewPlugin,
            ),
            (command::CommandPlugin, output::AgentExportsPlugin),
            clipboard::ClipboardPlugin,
            export_panel::ExportPanelPlugin,
            editor::EditorPlugin,
            keymap::KeymapPlugin,
            notice::NoticePlugin,
            restore_menu::RestoreMenuPlugin,
            object::ObjectPlugin,
            object_window::ObjectWindowPlugin {
                first: first.clone(),
            },
        ))
        .add_systems(Startup, spawn_camera);
        #[cfg(not(target_family = "wasm"))]
        app.add_plugins(ui::connect::ConnectPlugin);
    }
}

/// Draws the box around the grid, as a wireframe.
#[cfg(feature = "distill-dev")]
fn wireframes(app: &mut App) {
    use bevy::pbr::wireframe::{WireframeConfig, WireframePlugin};
    app.add_plugins(WireframePlugin::default())
        .insert_resource(WireframeConfig {
            global: false,
            default_color: Color::BLACK,
            ..default()
        });
}

/// Whether there is a display on which a window can be opened. On Linux, this is a Wayland or X
/// server, and there may be neither if the app runs over SSH or on a build server.
fn has_display() -> bool {
    !cfg!(target_os = "linux")
        || ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// Whether `DISTILL_NO_VSYNC` is set. If so, frames are drawn as fast as possible, so that the
/// frame time shows how long drawing really takes.
fn no_vsync() -> bool {
    std::env::var_os("DISTILL_NO_VSYNC").is_some()
}

/// Frames wait for the display to refresh, unless [`no_vsync`] is true.
fn present_mode() -> PresentMode {
    if no_vsync() {
        PresentMode::AutoNoVsync
    } else {
        PresentMode::AutoVsync
    }
}

/// The camera starts on the +Z side and looks at the origin, where the result is drawn.
fn spawn_camera(mut commands: Commands) {
    let orbit = OrbitCamera::looking_from(Vec3::new(0.0, 5.0, 10.0), Vec3::ZERO);
    commands.spawn((Camera3d::default(), MainCamera, orbit, orbit.transform()));
}

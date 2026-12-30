//! The app without a window. It has just enough to carry out a job from the command line and
//! exit.

use std::time::Duration;

use bevy::{app::ScheduleRunnerPlugin, log::LogPlugin, prelude::*, winit::WinitPlugin};
use distill_bevy::DistillPlugins;

use crate::{
    cli::{job::JobPlugin, launch::Job},
    command::CommandPlugin,
    gpu,
    object::ObjectPlugin,
};

/// Carries out `job`, and returns whether it worked.
pub fn run(job: Job) -> AppExit {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(gpu::render_plugin())
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                close_when_requested: false,
                ..default()
            })
            // Only log warnings and errors, unless RUST_LOG asks for more.
            .set(LogPlugin {
                level: bevy::log::Level::WARN,
                ..default()
            })
            // Nothing is reloaded during the run.
            .set(AssetPlugin {
                watch_for_changes_override: Some(false),
                ..default()
            })
            .disable::<WinitPlugin>(),
    )
    // Without a window, nothing else runs frames, and the default runner only runs one.
    .add_plugins(ScheduleRunnerPlugin::run_loop(Duration::ZERO))
    .add_plugins((
        DistillPlugins,
        gpu::MemoryPlugin,
        CommandPlugin,
        ObjectPlugin,
    ))
    .add_plugins(JobPlugin { job, exits: true });
    app.run()
}

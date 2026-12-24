//! The app without a window: just enough of it to carry out a job from the command line and
//! exit.

use std::time::Duration;

use bevy::{app::ScheduleRunnerPlugin, log::LogPlugin, prelude::*, winit::WinitPlugin};
use distill_bevy::DistillPlugins;

use crate::{
    command::CommandPlugin, gpu, job::JobPlugin, launch::Job, object::ObjectPlugin,
    output::OutputPlugin,
};

/// Carries out `job` and answers with how it went.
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
            // Warnings and errors only, unless RUST_LOG asks for more.
            .set(LogPlugin {
                level: bevy::log::Level::WARN,
                ..default()
            })
            // Nothing is reloaded during a run.
            .set(AssetPlugin {
                watch_for_changes_override: Some(false),
                ..default()
            })
            .disable::<WinitPlugin>(),
    )
    // Without a window nothing else runs frames: the default runner runs one.
    .add_plugins(ScheduleRunnerPlugin::run_loop(Duration::ZERO))
    .add_plugins((DistillPlugins, CommandPlugin, OutputPlugin, ObjectPlugin))
    .add_plugins(JobPlugin { job, exits: true });
    app.run()
}

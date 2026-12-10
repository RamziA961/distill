//! Running an object's pipeline without a window: open it, wait for the pipeline to settle,
//! check every step ran, write the result, and exit. What it writes goes to stdout, one
//! mesh file or slice folder a line; what went wrong goes to stderr, and the exit code says
//! whether anything did.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use bevy::{app::ScheduleRunnerPlugin, log::LogPlugin, prelude::*, winit::WinitPlugin};
use distill_bevy::{DistillPlugins, Pipeline, PipelineStatus, Scripts, SdfPipeline};

use crate::{
    command::{self, Command, CommandPlugin, Outcome},
    launch::RunArgs,
    object::{ObjectPlugin, is_object_file},
    output::OutputPlugin,
};

/// How long the pipeline may take to settle before the run gives up.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Runs `args` and answers with how it went.
pub fn run(args: RunArgs) -> AppExit {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                close_when_requested: false,
                ..default()
            })
            // Warnings and errors only, unless RUST_LOG asks for more: stdout is for the
            // files written.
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
    .insert_resource(Run {
        args,
        stage: Stage::Open,
    })
    .add_systems(Update, drive);
    app.run()
}

/// The run asked for, and how far it has got.
#[derive(Resource)]
struct Run {
    args: RunArgs,
    stage: Stage,
}

enum Stage {
    Open,
    /// Waiting for the pipeline to settle, since this time.
    Settle(Instant),
    Done,
}

/// Opens the file, waits for its pipeline to settle, and writes the result once every step
/// ran.
fn drive(world: &mut World) {
    let stage = std::mem::replace(&mut world.resource_mut::<Run>().stage, Stage::Done);
    let args = &world.resource::<Run>().args;
    let (file, export, name, slices) = (
        args.file.clone(),
        args.export.clone(),
        args.name.clone(),
        args.slices,
    );
    let next = match stage {
        Stage::Open => match open(world, &file) {
            Ok(()) => Stage::Settle(Instant::now()),
            Err(problem) => return fail(world, &problem),
        },
        Stage::Settle(since) => {
            if !settled(world) {
                if since.elapsed() > SETTLE_TIMEOUT {
                    let seconds = SETTLE_TIMEOUT.as_secs();
                    return fail(
                        world,
                        &format!("The pipeline did not settle in {seconds} s."),
                    );
                }
                Stage::Settle(since)
            } else {
                let problems = problems(world);
                if !problems.is_empty() {
                    return fail(world, &problems.join("\n"));
                }
                match write(world, export, name, slices.map(Into::into)) {
                    Ok(()) => {
                        world.write_message(AppExit::Success);
                        Stage::Done
                    }
                    Err(problem) => return fail(world, &problem),
                }
            }
        }
        Stage::Done => Stage::Done,
    };
    world.resource_mut::<Run>().stage = next;
}

/// Says what went wrong and ends the run with exit code 1.
fn fail(world: &mut World, problem: &str) {
    eprintln!("{problem}");
    world.write_message(AppExit::from_code(1));
}

/// Opens `file`: an object file, or a mesh as an object with no steps.
fn open(world: &mut World, file: &Path) -> Result<(), String> {
    let path = file.to_path_buf();
    let command = if is_object_file(file) {
        Command::Open {
            path,
            discard_unsaved: false,
        }
    } else {
        Command::Import {
            path,
            discard_unsaved: false,
        }
    };
    command::run(world, command)
        .map(drop)
        .map_err(|error| error.to_string())
}

/// Whether the opened model's pipeline has settled.
fn settled(world: &mut World) -> bool {
    let mut statuses = world.query::<&PipelineStatus>();
    let mut statuses = statuses.iter(world).peekable();
    statuses.peek().is_some() && statuses.all(PipelineStatus::is_settled)
}

/// Why the pipeline, or any of its steps that is on, did not run as written: each a line
/// naming the step.
fn problems(world: &mut World) -> Vec<String> {
    let mut models = world.query::<(&SdfPipeline, &PipelineStatus)>();
    let pipelines = world.resource::<Assets<Pipeline>>();
    let scripts = world.resource::<Scripts>();
    let mut problems = Vec::new();
    for (target, status) in models.iter(world) {
        if let Some(error) = status.error() {
            problems.push(format!("The pipeline could not run: {error}"));
        }
        let Some(pipeline) = pipelines.get(&target.pipeline) else {
            continue;
        };
        for (index, step) in pipeline.steps.iter().enumerate() {
            if !step.enabled {
                continue;
            }
            let name = match step.name.as_deref() {
                Some(name) if !name.trim().is_empty() => format!("{} ({name})", index + 1),
                _ => (index + 1).to_string(),
            };
            // The error starts with its line and column.
            if let Some(error) = scripts.get(&step.script).and_then(|c| c.error()) {
                problems.push(format!("Step {name} does not compile: {error}"));
            } else if let Some(error) = status.step_error(index) {
                problems.push(format!("Step {name} did not run: {error}"));
            }
        }
    }
    problems
}

/// Writes the mesh, and the slices if asked for, into `dir`, named `name` or after the
/// object, printing each file written.
fn write(
    world: &mut World,
    dir: PathBuf,
    name: Option<String>,
    slices: Option<distill_protocol::SliceKind>,
) -> Result<(), String> {
    let mut commands = vec![Command::ExportMesh {
        dir: Some(dir.clone()),
        name: name.clone(),
    }];
    if let Some(kind) = slices {
        commands.push(Command::ExportSlices {
            dir: Some(dir),
            kind: Some(kind),
            name,
        });
    }
    for command in commands {
        match command::run(world, command).map_err(|error| error.to_string())? {
            Outcome::Written { files, .. } => {
                for file in files {
                    println!("{}", file.display());
                }
            }
            Outcome::Slices { dir, .. } => println!("{}", dir.display()),
            _ => {}
        }
    }
    Ok(())
}

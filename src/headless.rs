//! Carrying out a command on an object without a window: open it, wait for the pipeline to
//! settle, check every step ran, carry out the command, such as writing the result, and
//! exit. What it writes goes to stdout, one mesh file or slice folder a line; what went
//! wrong goes to stderr, and the exit code says whether anything did.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use bevy::{app::ScheduleRunnerPlugin, log::LogPlugin, prelude::*, winit::WinitPlugin};
use distill_bevy::{DistillPlugins, Pipeline, PipelineStatus, Scripts, SdfPipeline};

use crate::{
    command::{self, Command, CommandPlugin, Outcome},
    gpu,
    launch::{ExportArgs, LaunchCommand},
    object::{ObjectPlugin, is_object_file},
    output::OutputPlugin,
};

/// Carries out `command` and answers with how it went.
pub fn run(command: LaunchCommand) -> AppExit {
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
        command,
        stage: Stage::Open,
    })
    .add_systems(Update, drive);
    app.run()
}

/// The command asked for, and how far it has got.
#[derive(Resource)]
struct Run {
    command: LaunchCommand,
    stage: Stage,
}

enum Stage {
    Open,
    /// Waiting for the pipeline to settle, since this time.
    Settle(Instant),
    Done,
}

/// Opens the file, waits for its pipeline to settle, and carries out the command once
/// every step ran.
fn drive(world: &mut World) {
    let stage = std::mem::replace(&mut world.resource_mut::<Run>().stage, Stage::Done);
    let object = world.resource::<Run>().command.object();
    let (file, timeout) = (object.file.clone(), object.timeout);
    let next = match stage {
        Stage::Open => match open(world, &file) {
            Ok(()) => Stage::Settle(Instant::now()),
            Err(problem) => return fail(world, &problem),
        },
        Stage::Settle(since) => {
            if !settled(world) {
                if since.elapsed() > Duration::from_secs(timeout) {
                    return fail(
                        world,
                        &format!(
                            "The pipeline did not finish in {timeout} s; --timeout gives it longer."
                        ),
                    );
                }
                Stage::Settle(since)
            } else {
                let problems = problems(world);
                if !problems.is_empty() {
                    return fail(world, &problems.join("\n"));
                }
                let outcome = match &world.resource::<Run>().command {
                    LaunchCommand::Export(ExportArgs {
                        dir, name, slices, ..
                    }) => {
                        let (dir, name, slices) = (dir.clone(), name.clone(), *slices);
                        write(world, dir, name, slices.map(Into::into))
                    }
                    LaunchCommand::Measure(args) => {
                        let request = args.request();
                        measure(world, request)
                    }
                };
                match outcome {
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
/// object, printing each mesh file written and then the slices' folder. They are written
/// into a folder beside `dir` and moved in once every one is, so a run that fails partway
/// leaves nothing behind.
fn write(
    world: &mut World,
    dir: PathBuf,
    name: Option<String>,
    slices: Option<distill_protocol::SliceKind>,
) -> Result<(), String> {
    let staging = staging_dir(&dir);
    let written = write_into(world, &staging, name, slices)
        .and_then(|written| move_into(&staging, &dir).map(|()| written));
    let _ = std::fs::remove_dir_all(&staging);
    let (mesh, sliced) = written?;
    for file in mesh {
        println!("{}", dir.join(file).display());
    }
    if sliced {
        println!("{}", dir.display());
    }
    Ok(())
}

/// Runs the export commands into `dir`: answers with the mesh files' names and whether
/// slices were written.
fn write_into(
    world: &mut World,
    dir: &Path,
    name: Option<String>,
    slices: Option<distill_protocol::SliceKind>,
) -> Result<(Vec<OsString>, bool), String> {
    let mut commands = vec![Command::ExportMesh {
        dir: Some(dir.to_path_buf()),
        name: name.clone(),
    }];
    if let Some(kind) = slices {
        commands.push(Command::ExportSlices {
            dir: Some(dir.to_path_buf()),
            kind: Some(kind),
            name,
        });
    }
    let (mut mesh, mut sliced) = (Vec::new(), false);
    for command in commands {
        match command::run(world, command).map_err(|error| error.to_string())? {
            Outcome::Written { files, .. } => {
                mesh.extend(
                    files
                        .iter()
                        .filter_map(|file| file.file_name())
                        .map(Into::into),
                );
            }
            Outcome::Slices { .. } => sliced = true,
            _ => {}
        }
    }
    Ok((mesh, sliced))
}

/// Where a run writes before moving its files into `dir`: a hidden folder beside it, on
/// the same disk so the move is a rename.
fn staging_dir(dir: &Path) -> PathBuf {
    let tag = format!(".distill-run-{}", std::process::id());
    match (dir.parent(), dir.file_name()) {
        (Some(parent), Some(name)) => parent.join(format!("{tag}-{}", name.to_string_lossy())),
        _ => dir.join(tag),
    }
}

/// Moves every file in `staging` into `dir`, made if missing.
fn move_into(staging: &Path, dir: &Path) -> Result<(), String> {
    let cannot =
        |error: std::io::Error| format!("Cannot move the files into {}: {error}", dir.display());
    std::fs::create_dir_all(dir).map_err(cannot)?;
    for entry in std::fs::read_dir(staging).map_err(cannot)? {
        let entry = entry.map_err(cannot)?;
        std::fs::rename(entry.path(), dir.join(entry.file_name())).map_err(cannot)?;
    }
    Ok(())
}

/// Measures the result as `request` asks and prints the answer as one line of JSON.
fn measure(world: &mut World, request: distill_protocol::MeasureParams) -> Result<(), String> {
    let measurement = world
        .run_system_cached_with(crate::measure::measure, request)
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    let json = serde_json::to_string(&measurement).map_err(|error| error.to_string())?;
    println!("{json}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_writes_beside_the_folder_it_was_given() {
        let id = std::process::id();
        assert_eq!(
            staging_dir(Path::new("out")),
            PathBuf::from(format!(".distill-run-{id}-out"))
        );
        assert_eq!(
            staging_dir(Path::new("/tmp/out")),
            PathBuf::from(format!("/tmp/.distill-run-{id}-out"))
        );
        assert_eq!(
            staging_dir(Path::new(".")),
            PathBuf::from(format!("./.distill-run-{id}"))
        );
    }
}

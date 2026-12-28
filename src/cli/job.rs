//! Carries out a job from the command line, with or without a window. It opens the object, waits
//! for its pipeline to settle, checks that every step ran, and writes or measures the result.
//! The output goes to stdout, with one mesh file or slice folder on each line. Errors go to
//! stderr, and are also shown in the window if there is one.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use bevy::prelude::*;
use distill_bevy::{Pipeline, PipelineStatus, Scripts, SdfPipeline};

use crate::{
    cli::launch::{ExportArgs, Job},
    command::{self, Command, CommandFailed, Outcome},
    error::UserError,
    object::is_object_file,
};

/// Carries out one job, starting with opening its object.
pub struct JobPlugin {
    pub job: Job,
    /// Whether the app exits once the job is done or has failed, with an exit code that says
    /// which. Otherwise it stays open with the object.
    pub exits: bool,
}

impl Plugin for JobPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Run {
            job: self.job.clone(),
            exits: self.exits,
            stage: Stage::Open,
        })
        .add_systems(Update, drive);
    }
}

/// The requested job, and how far it has got.
#[derive(Resource)]
struct Run {
    job: Job,
    exits: bool,
    stage: Stage,
}

enum Stage {
    Open,
    /// Waiting for the pipeline to settle, since this time.
    Settle(Instant),
    Done,
}

/// Opens the file, waits for its pipeline to settle, and carries out the job once every step has
/// run.
fn drive(world: &mut World) {
    let stage = std::mem::replace(&mut world.resource_mut::<Run>().stage, Stage::Done);
    let object = world.resource::<Run>().job.object();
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
                let outcome = match &world.resource::<Run>().job {
                    Job::Export(args) => {
                        let args = args.clone();
                        write(world, &args)
                    }
                    Job::Measure(args) => {
                        let request = args.request();
                        measure(world, request)
                    }
                };
                match outcome {
                    Ok(()) => {
                        finish(world, AppExit::Success);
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

/// Reports what went wrong. Exits with code 1 if the app should exit after the job.
fn fail(world: &mut World, problem: &str) {
    eprintln!("{problem}");
    world.write_message(CommandFailed(UserError::new(problem)));
    finish(world, AppExit::from_code(1));
}

/// Exits with `exit`, unless the app stays open after the job.
fn finish(world: &mut World, exit: AppExit) {
    if world.resource::<Run>().exits {
        world.write_message(exit);
    }
}

/// Opens `file`, which is either an object file, or a mesh that becomes an object without steps.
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

/// Whether the pipeline of the opened model has settled.
pub(crate) fn settled(world: &mut World) -> bool {
    let mut statuses = world.query::<&PipelineStatus>();
    let mut statuses = statuses.iter(world).peekable();
    statuses.peek().is_some() && statuses.all(PipelineStatus::is_settled)
}

/// Why the pipeline, or any of its steps that are switched on, did not run as written. Each line
/// names the step.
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
            let name = match step.label() {
                Some(name) => format!("{} ({name})", index + 1),
                None => (index + 1).to_string(),
            };
            // The error starts with its line and column.
            let compiled = step.script().and_then(|script| scripts.get(script));
            if let Some(error) = compiled.and_then(|compiled| compiled.error()) {
                problems.push(format!("Step {name} does not compile: {error}"));
            } else if let Some(error) = status.step_error(index) {
                problems.push(format!("Step {name} did not run: {error}"));
            }
        }
    }
    problems
}

/// Writes the mesh, and the slices if `args` asks for them. Prints each mesh file, and then the
/// folder of the slices. Everything is first written into a folder next to `dir`, and only moved
/// into `dir` once it is complete. A run that fails partway therefore leaves nothing behind.
fn write(world: &mut World, args: &ExportArgs) -> Result<(), String> {
    let dir = &args.dir;
    let staging = staging_dir(dir);
    let written = write_into(world, &staging, args)
        .and_then(|written| move_into(&staging, dir).map(|()| written));
    let _ = std::fs::remove_dir_all(&staging);
    let (files, in_folder) = written?;
    for file in files {
        println!("{}", dir.join(file).display());
    }
    if in_folder {
        println!("{}", dir.display());
    }
    Ok(())
}

/// Runs the export commands that `args` asks for, and writes into `dir`. Returns the names of
/// the files, and whether slices were written as separate files, whose names are not included.
fn write_into(
    world: &mut World,
    dir: &Path,
    args: &ExportArgs,
) -> Result<(Vec<OsString>, bool), String> {
    let mut commands = vec![Command::ExportMesh {
        dir: Some(dir.to_path_buf()),
        name: args.name.clone(),
        format: Some(args.format),
        overwrite: true,
    }];
    if let Some(kind) = args.slices {
        commands.push(Command::ExportSlices {
            dir: Some(dir.to_path_buf()),
            kind: Some(kind),
            name: args.name.clone(),
            unzipped: args.unzipped,
            overwrite: true,
        });
    }
    let (mut written, mut in_folder) = (Vec::new(), false);
    for command in commands {
        match command::run(world, command).map_err(|error| error.to_string())? {
            Outcome::Written { files, .. } => {
                written.extend(
                    files
                        .iter()
                        .filter_map(|file| file.file_name())
                        .map(Into::into),
                );
            }
            Outcome::Slices { .. } => in_folder = true,
            _ => {}
        }
    }
    Ok((written, in_folder))
}

/// Where a run writes before its files are moved into `dir`. This is a hidden folder next to it,
/// on the same disk, so that moving only means renaming.
fn staging_dir(dir: &Path) -> PathBuf {
    let tag = format!(".distill-run-{}", std::process::id());
    match (dir.parent(), dir.file_name()) {
        (Some(parent), Some(name)) => parent.join(format!("{tag}-{}", name.to_string_lossy())),
        _ => dir.join(tag),
    }
}

/// Moves every file in `staging` into `dir`, which is created if it does not exist.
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

/// Measures the result as `request` asks, and prints the answer as one line of JSON.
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

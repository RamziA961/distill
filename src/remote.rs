//! A control server for driving the app from outside, such as from a coding agent: Bevy's
//! remote protocol (JSON-RPC over HTTP on localhost:15702), with distill's own methods
//! beside Bevy's. Built only with the `remote` feature, as anything on the machine can then
//! change the app. `scripts/brp` calls a method from the shell.
//!
//! - `distill/screenshot` `{"path"?}`: writes the window, editor included, to a PNG, by
//!   default in a new `temp/screenshot-NNN` folder, and returns its path. The file appears a
//!   frame or two later, whole: it is written beside and renamed into place.
//! - `distill/command` `{"command", ...}`: carries out a [`Command`], such as
//!   `{"command": "add_step", "script": "..."}`, and answers with its outcome: the step
//!   added, the path saved at or the files written. A command that cannot be carried out
//!   answers with why, as an error.
//! - `distill/action` `{"action"}`: takes a keymap action, as its key or button would, such
//!   as `"FrameAll"` or `"Help"`. Actions that ask for a path open their dialog.
//! - `distill/camera` `{"target"?, "distance"?, "yaw"?, "pitch"?}`: moves the orbit camera
//!   by whichever are given (angles in radians) and returns where it is.
//! - `distill/status`: the open object, its pipeline's steps with their errors, and the
//!   frame time.

use std::path::{Path, PathBuf};

use bevy::{
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    prelude::*,
    remote::{BrpError, BrpResult, RemotePlugin, http::RemoteHttpPlugin},
    render::view::screenshot::{Screenshot, ScreenshotCaptured},
};
use distill_bevy::{Pipeline, PipelineStatus, ScriptSource, Scripts, SdfPipeline};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    camera::{marker::CameraMarkerPrimary, orbit::OrbitCamera},
    command::{self, Command},
    keymap::Action,
    object::OpenObject,
    output::new_output_dir,
};

pub struct DistillRemotePlugin;

impl Plugin for DistillRemotePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            RemotePlugin::default()
                .with_method_main("distill/screenshot", screenshot)
                .with_method_main("distill/command", command)
                .with_method_main("distill/action", action)
                .with_method_main("distill/camera", camera)
                .with_method_main("distill/status", status),
            RemoteHttpPlugin::default(),
        ));
    }
}

/// `params` read as `T`, with no params read as `{}`.
fn parse<T: for<'de> Deserialize<'de>>(params: Option<Value>) -> BrpResult<T> {
    serde_json::from_value(params.unwrap_or_else(|| json!({}))).map_err(|error| BrpError {
        code: bevy::remote::error_codes::INVALID_PARAMS,
        message: error.to_string(),
        data: None,
    })
}

#[derive(Deserialize)]
struct ScreenshotParams {
    path: Option<PathBuf>,
}

fn screenshot(In(params): In<Option<Value>>, mut commands: Commands) -> BrpResult {
    let ScreenshotParams { path } = parse(params)?;
    let path = match path {
        Some(path) => path,
        None => new_output_dir("screenshot")
            .map_err(BrpError::internal)?
            .join("window.png"),
    };
    let written = path.clone();
    commands.spawn(Screenshot::primary_window()).observe(
        move |captured: On<ScreenshotCaptured>| {
            if let Err(error) = save_png(&captured.image, &written) {
                error!("Cannot write the screenshot {}: {error}", written.display());
            }
        },
    );
    Ok(json!({ "path": path }))
}

/// Writes `image` as an RGB PNG at `path`, through a file beside it, so that a reader never
/// sees half of it.
fn save_png(image: &Image, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let rgb = image.clone().try_into_dynamic()?.into_rgb8();
    let part = path.with_extension("png.part");
    rgb.save_with_format(&part, image::ImageFormat::Png)?;
    std::fs::rename(&part, path)?;
    Ok(())
}

/// The error code of a command that could not be carried out.
const COMMAND_FAILED: i16 = 1;

fn command(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let command: Command = parse(params)?;
    let outcome = command::run(world, command).map_err(|error| BrpError {
        code: COMMAND_FAILED,
        message: error.to_string(),
        data: None,
    })?;
    serde_json::to_value(outcome).map_err(BrpError::internal)
}

#[derive(Deserialize)]
struct ActionParams {
    action: Action,
}

fn action(In(params): In<Option<Value>>, mut actions: MessageWriter<Action>) -> BrpResult {
    let ActionParams { action } = parse(params)?;
    actions.write(action);
    Ok(Value::Null)
}

#[derive(Deserialize)]
struct CameraParams {
    target: Option<[f32; 3]>,
    distance: Option<f32>,
    yaw: Option<f32>,
    pitch: Option<f32>,
}

fn camera(
    In(params): In<Option<Value>>,
    mut orbit: Single<&mut OrbitCamera, With<CameraMarkerPrimary>>,
) -> BrpResult {
    let CameraParams {
        target,
        distance,
        yaw,
        pitch,
    } = parse(params)?;
    if let Some(target) = target {
        orbit.target = Vec3::from(target);
    }
    if let Some(distance) = distance {
        orbit.distance = distance;
    }
    if let Some(yaw) = yaw {
        orbit.yaw = yaw;
    }
    if let Some(pitch) = pitch {
        orbit.pitch = pitch;
    }
    Ok(json!({
        "target": orbit.target.to_array(),
        "distance": orbit.distance,
        "yaw": orbit.yaw,
        "pitch": orbit.pitch,
    }))
}

fn status(
    In(_): In<Option<Value>>,
    object: Option<Res<OpenObject>>,
    targets: Query<(&SdfPipeline, Option<&PipelineStatus>)>,
    pipelines: Res<Assets<Pipeline>>,
    sources: Res<Assets<ScriptSource>>,
    scripts: Res<Scripts>,
    diagnostics: Option<Res<DiagnosticsStore>>,
) -> BrpResult {
    let object = object.map(|object| {
        json!({
            "name": object.name(),
            "path": object.path(),
            "unsaved": object.unsaved(&pipelines, &sources),
        })
    });
    let pipeline = targets.iter().next().map(|(target, status)| {
        let steps = pipelines
            .get(&target.pipeline)
            .map_or(Vec::new(), |pipeline| {
                pipeline
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(index, step)| {
                        let compile_error = scripts.get(&step.script).and_then(|c| c.error());
                        json!({
                            "name": step.name,
                            "enabled": step.enabled,
                            "compile_error": compile_error.map(|error| json!({
                                "message": error.to_string(),
                                "line": error.location().map(|location| location.line),
                            })),
                            "step_error": status
                                .and_then(|status| status.step_error(index))
                                .map(ToString::to_string),
                        })
                    })
                    .collect()
            });
        json!({
            "steps": steps,
            "preview": target.preview,
            "error": status.and_then(|status| status.error()).map(ToString::to_string),
        })
    });
    let frame_time_ms = diagnostics.and_then(|store| {
        store
            .get(&FrameTimeDiagnosticsPlugin::FRAME_TIME)?
            .smoothed()
    });
    Ok(json!({
        "object": object,
        "pipeline": pipeline,
        "frame_time_ms": frame_time_ms,
    }))
}

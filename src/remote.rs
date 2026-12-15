//! A control server for driving the app from outside, such as from a coding agent: Bevy's
//! remote protocol (JSON-RPC over HTTP on localhost:15702), with distill's own methods
//! beside Bevy's. Built only with the `remote` feature, as anything on the machine can then
//! change the app. `scripts/brp` calls a method from the shell. The methods' names,
//! parameters and results are `distill_protocol`'s, which clients share.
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
//! - `distill/measure` `{"step"?, "extents"?, "rays"?, "points"?}`: measures the model as
//!   the pipeline, or a step, leaves it, from its field read back from the GPU: the solid's
//!   box within regions, where rays cross the surface, and the distance at points.
//! - `distill/status`: the open object, its pipeline's steps with their errors, and the
//!   frame time.

use std::path::Path;

use bevy::{
    camera::primitives::Aabb,
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    prelude::*,
    remote::{BrpError, BrpResult, RemotePlugin, http::RemoteHttpPlugin},
    render::view::screenshot::{Screenshot as Capture, ScreenshotCaptured},
};
use distill_bevy::{
    GridRoom, Pipeline, PipelineStatus as RunStatus, ScriptSource, Scripts, SdfData, SdfPipeline,
    VoxelResolution,
};
use distill_protocol::{
    Bounds, COMMAND_FAILED, CameraParams, CameraState, Coarsened, CompileError, Grid, ModelStatus,
    ObjectStatus, Parameter, PipelineStatus, REFUSED, Screenshot, ScreenshotParams, Sides, Status,
    StatusParams, StepStatus, method,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    camera::{marker::CameraMarkerPrimary, orbit::OrbitCamera},
    command::{self, Command},
    keymap::Action,
    object::{Actor, History, OpenObject},
    output::new_output_dir,
};

mod library;
mod measure;
mod render;

pub struct DistillRemotePlugin;

impl Plugin for DistillRemotePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            RemotePlugin::default()
                .with_method_main(method::SCREENSHOT, screenshot)
                .with_method_main(method::COMMAND, command)
                .with_method_main(method::ACTION, action)
                .with_method_main(method::CAMERA, camera)
                .with_method_main(method::RENDER, render::render)
                .with_method_main(method::VIEW, render::view)
                .with_method_main(method::MEASURE, measure::measure)
                .with_method_main(method::LIBRARY, |In(_): In<Option<Value>>| {
                    answer(library::library())
                })
                .with_method_main(method::STATUS, status),
            RemoteHttpPlugin::default(),
        ))
        .add_systems(Update, (render::layer_subjects, render::capture_renders));
    }
}

/// `params` read as `T`, with no params read as `{}`.
fn parse<T: for<'de> Deserialize<'de>>(params: Option<Value>) -> BrpResult<T> {
    serde_json::from_value(params.unwrap_or_else(|| json!({})))
        .map_err(|error| invalid(error.to_string()))
}

fn invalid(message: String) -> BrpError {
    BrpError {
        code: bevy::remote::error_codes::INVALID_PARAMS,
        message,
        data: None,
    }
}

/// A request the app cannot do as things stand.
fn refused(message: &str) -> BrpError {
    BrpError {
        code: REFUSED,
        message: message.to_string(),
        data: None,
    }
}

fn answer(result: impl Serialize) -> BrpResult {
    serde_json::to_value(result).map_err(BrpError::internal)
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
    commands
        .spawn(Capture::primary_window())
        .observe(move |captured: On<ScreenshotCaptured>| {
            if let Err(error) = save_png(&captured.image, &written) {
                error!("Cannot write the screenshot {}: {error}", written.display());
            }
        });
    answer(Screenshot { path })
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

fn command(In(params): In<Option<Value>>, world: &mut World) -> BrpResult {
    let command: Command = parse(params)?;
    let outcome = command::run_by(world, command, Actor::Agent).map_err(|error| BrpError {
        code: COMMAND_FAILED,
        message: error.to_string(),
        data: None,
    })?;
    answer(outcome)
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
    answer(CameraState {
        target: orbit.target.to_array(),
        distance: orbit.distance,
        yaw: orbit.yaw,
        pitch: orbit.pitch,
    })
}

/// What the status reads of the model's entity.
type Model = (
    &'static SdfPipeline,
    Option<&'static RunStatus>,
    Option<&'static Aabb>,
    Option<&'static SdfData>,
    Option<&'static GridRoom>,
    Option<&'static distill_bevy::Coarsened>,
);

fn status(
    In(params): In<Option<Value>>,
    (object, history): (Option<Res<OpenObject>>, Res<History>),
    targets: Query<Model>,
    pipelines: Res<Assets<Pipeline>>,
    sources: Res<Assets<ScriptSource>>,
    scripts: Res<Scripts>,
    (resolution, diagnostics): (Res<VoxelResolution>, Option<Res<DiagnosticsStore>>),
) -> BrpResult {
    let StatusParams {
        scripts: with_scripts,
    } = parse(params)?;
    let object = object.map(|object| ObjectStatus {
        name: object.name().to_string(),
        path: object.path().map(Path::to_path_buf),
        unsaved: object.unsaved(&pipelines, &sources),
        undo: history.to_undo().map(|entry| entry.change.clone()),
        redo: history.to_redo().map(|entry| entry.change.clone()),
    });
    let target = targets.iter().next();
    let model = target.and_then(|(_, _, aabb, sdf, room, coarsened)| {
        // The mesh's own bounds: its entity's transform only scales it for the view.
        let aabb = aabb?;
        let (min, max) = (Vec3::from(aabb.min()), Vec3::from(aabb.max()));
        Some(ModelStatus {
            bounds: Bounds::new(min.to_array(), max.to_array()),
            grid: sdf.map(|sdf| {
                let grid = &sdf.grid;
                let bounds = grid.bounds();
                let sides = |sides: distill_bevy::Sides| Sides {
                    low: sides.low.to_array(),
                    high: sides.high.to_array(),
                };
                Grid {
                    min: bounds.min.to_array(),
                    max: bounds.max.to_array(),
                    resolution: grid.resolution.to_array(),
                    voxel_size: grid.voxel_size,
                    room: sides(room.and_then(GridRoom::applied).unwrap_or_default()),
                    grown: sides(room.map(GridRoom::grown).unwrap_or_default()),
                    cut: room.map_or(Vec::new(), |room| {
                        let names = ["-x", "+x", "-y", "+y", "-z", "+z"];
                        (names.iter().zip(room.cut()))
                            .filter(|(_, cut)| *cut)
                            .map(|(name, _)| name.to_string())
                            .collect()
                    }),
                    coarsened: coarsened
                        .filter(|coarsened| coarsened.resolution < resolution.0)
                        .map(|coarsened| Coarsened {
                            resolution_set: resolution.0,
                            resolution_used: coarsened.resolution,
                            bricks: coarsened.bricks,
                            most_bricks: coarsened.most,
                        }),
                }
            }),
        })
    });
    let pipeline = target.map(|(target, run, _, sdf, _, _)| {
        let steps = pipelines
            .get(&target.pipeline)
            .map_or(Vec::new(), |pipeline| {
                pipeline
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(index, step)| {
                        let compiled = scripts.get(&step.script);
                        let declared = compiled
                            .and_then(|compiled| compiled.script())
                            .map_or(&[][..], |script| script.parameters());
                        let value = |name: &str| {
                            step.values
                                .iter()
                                .find(|(given, _)| given == name)
                                .map(|(_, value)| *value)
                        };
                        StepStatus {
                            name: step.name.clone(),
                            enabled: step.enabled,
                            compile_error: compiled.and_then(|compiled| compiled.error()).map(
                                |error| CompileError {
                                    message: error.to_string(),
                                    line: error.location().map(|location| location.line),
                                },
                            ),
                            step_error: run
                                .and_then(|run| run.step_error(index))
                                .map(ToString::to_string),
                            leaked: run.is_some_and(|run| run.leaked(index)),
                            parameters: declared
                                .iter()
                                .map(|parameter| Parameter {
                                    name: parameter.name.clone(),
                                    ty: parameter.ty.to_string(),
                                    default: parameter.default,
                                    required: parameter.required,
                                    value: value(&parameter.name),
                                })
                                .collect(),
                            unknown_values: step
                                .values
                                .iter()
                                .filter(|(name, _)| {
                                    compiled.and_then(|c| c.script()).is_some()
                                        && !declared.iter().any(|p| p.name == *name)
                                })
                                .cloned()
                                .collect(),
                            script: with_scripts
                                .then(|| sources.get(&step.script).map(|s| s.text.clone()))
                                .flatten(),
                        }
                    })
                    .collect()
            });
        PipelineStatus {
            settled: run.is_some_and(RunStatus::is_settled),
            steps,
            preview: target.preview,
            error: run.and_then(RunStatus::error).map(ToString::to_string),
            steepness: sdf.map_or(1.0, |sdf| sdf.steepness),
        }
    });
    let frame_time_ms = diagnostics.and_then(|store| {
        store
            .get(&FrameTimeDiagnosticsPlugin::FRAME_TIME)?
            .smoothed()
    });
    answer(Status {
        object,
        model,
        pipeline,
        frame_time_ms,
    })
}

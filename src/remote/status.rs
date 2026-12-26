//! `distill/status`: the open object, its model and its pipeline's steps, as they are now.

use std::path::Path;

use bevy::{
    camera::primitives::Aabb,
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    ecs::{query::QueryData, system::SystemParam},
    prelude::*,
    remote::BrpResult,
};
use distill_bevy::{
    FACE_NAMES, FieldSource, GridRoom, Pipeline, PipelineStatus as RunStatus, PipelineStep,
    ScriptSource, Scripts, SdfData, SdfPipeline, StepKind, VoxelResolution,
};
use distill_protocol::{
    Bounds, Coarsened, CompileError, Grid, ModelStatus, ObjectStatus, Parameter, PipelineStatus,
    Sides, Status, StatusParams, StepStatus,
};
use serde_json::Value;

use super::{answer, parse};
use crate::{
    editor::ModelTotals,
    object::{History, OpenObject},
    operation,
};

/// What the status reads of the model's entity.
#[derive(QueryData)]
pub(super) struct Model {
    pipeline: &'static SdfPipeline,
    run: Option<&'static RunStatus>,
    /// What its steps start from, once a mesh is ready to voxelize.
    source: Option<&'static FieldSource>,
    /// The mesh's own bounds, or the work box's: the entity's transform only scales it for the
    /// view.
    bounds: Option<&'static Aabb>,
    sdf: Option<&'static SdfData>,
    room: Option<&'static GridRoom>,
    coarsened: Option<&'static distill_bevy::Coarsened>,
}

/// The pipelines and scripts, what has compiled, and what has been measured.
#[derive(SystemParam)]
pub(super) struct Sources<'w> {
    pipelines: Res<'w, Assets<Pipeline>>,
    sources: Res<'w, Assets<ScriptSource>>,
    scripts: Res<'w, Scripts>,
    totals: Res<'w, ModelTotals>,
}

pub(super) fn status(
    In(params): In<Option<Value>>,
    object: Option<Res<OpenObject>>,
    history: Res<History>,
    models: Query<Model>,
    sources: Sources,
    resolution: Res<VoxelResolution>,
    diagnostics: Option<Res<DiagnosticsStore>>,
) -> BrpResult {
    let StatusParams { scripts } = parse(params)?;
    let model = models.iter().next();
    answer(Status {
        object: object.map(|object| object_status(&object, &history, &sources)),
        model: model
            .as_ref()
            .and_then(|model| model_status(model, *resolution)),
        pipeline: model
            .as_ref()
            .map(|model| pipeline_status(model, &sources, scripts)),
        frame_time_ms: diagnostics.and_then(|store| {
            store
                .get(&FrameTimeDiagnosticsPlugin::FRAME_TIME)?
                .smoothed()
        }),
    })
}

fn object_status(object: &OpenObject, history: &History, sources: &Sources) -> ObjectStatus {
    ObjectStatus {
        name: object.name().to_string(),
        path: object.path().map(Path::to_path_buf),
        unsaved: object.unsaved(&sources.pipelines, &sources.sources),
        undo: history.to_undo().map(|entry| entry.change.clone()),
        redo: history.to_redo().map(|entry| entry.change.clone()),
    }
}

fn model_status(model: &ModelItem, resolution: VoxelResolution) -> Option<ModelStatus> {
    let bounds = model.bounds?;
    let (min, max) = (Vec3::from(bounds.min()), Vec3::from(bounds.max()));
    Some(ModelStatus {
        bounds: Bounds::new(min.to_array(), max.to_array()),
        work_box: match model.source {
            Some(FieldSource::Blank(work_box)) => Some(work_box.side()),
            _ => None,
        },
        grid: model.sdf.map(|sdf| grid_status(sdf, model, resolution)),
    })
}

fn grid_status(sdf: &SdfData, model: &ModelItem, VoxelResolution(set): VoxelResolution) -> Grid {
    let bounds = sdf.grid.bounds();
    let room = model.room.and_then(GridRoom::applied).unwrap_or_default();
    Grid {
        min: bounds.min.to_array(),
        max: bounds.max.to_array(),
        resolution: sdf.grid.resolution.to_array(),
        voxel_size: sdf.grid.voxel_size,
        room: Sides {
            low: room.low.to_array(),
            high: room.high.to_array(),
        },
        cut: model.room.map_or(Vec::new(), cut_sides),
        coarsened: model
            .coarsened
            .filter(|coarsened| coarsened.resolution < set)
            .map(|coarsened| Coarsened {
                resolution_set: set,
                resolution_used: coarsened.resolution,
                bricks: coarsened.bricks,
                most_bricks: coarsened.most,
            }),
    }
}

/// The names of the sides the result is cut off at.
fn cut_sides(room: &GridRoom) -> Vec<String> {
    FACE_NAMES
        .iter()
        .zip(room.cut())
        .filter(|(_, cut)| *cut)
        .map(|(name, _)| name.to_string())
        .collect()
}

fn pipeline_status(model: &ModelItem, sources: &Sources, with_scripts: bool) -> PipelineStatus {
    let run = model.run;
    let pipeline = sources.pipelines.get(&model.pipeline.pipeline);
    let steps = pipeline.map_or(&[][..], |pipeline| &pipeline.steps);
    PipelineStatus {
        settled: run.is_some_and(RunStatus::is_settled),
        measured: sources.totals.current,
        steps: steps
            .iter()
            .enumerate()
            .map(|(index, step)| StepStatus {
                step_error: run
                    .and_then(|run| run.step_error(index))
                    .map(ToString::to_string),
                leaked: run.is_some_and(|run| run.leaked(index)),
                ..step_status(step, sources, with_scripts)
            })
            .collect(),
        preview: model.pipeline.preview,
        error: run.and_then(RunStatus::error).map(ToString::to_string),
        steepness: model.sdf.map_or(1.0, |sdf| sdf.steepness),
    }
}

/// `step` and its script, whatever its last run found.
fn step_status(step: &PipelineStep, sources: &Sources, with_script: bool) -> StepStatus {
    let run = match &step.kind {
        StepKind::Script(run) => run,
        StepKind::BuiltIn(operation) => {
            return StepStatus {
                name: step.name.clone(),
                enabled: step.enabled,
                built_in: Some(operation::for_client(*operation)),
                ..default()
            };
        }
    };
    let compiled = sources.scripts.get(&run.source);
    let script = compiled.and_then(|compiled| compiled.script());
    let declared = script.map_or(&[][..], |script| script.parameters());
    let value = |name: &str| {
        let given = run.values.iter().find(|(given, _)| given == name);
        given.map(|(_, value)| *value)
    };
    let is_unknown = |name: &str| script.is_some() && !declared.iter().any(|p| p.name == name);
    StepStatus {
        name: step.name.clone(),
        enabled: step.enabled,
        built_in: None,
        compile_error: compiled
            .and_then(|compiled| compiled.error())
            .map(|error| CompileError {
                message: error.to_string(),
                line: error.location().map(|location| location.line),
            }),
        step_error: None,
        leaked: false,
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
        unknown_values: run
            .values
            .iter()
            .filter(|(name, _)| is_unknown(name))
            .cloned()
            .collect(),
        script: with_script
            .then(|| sources.sources.get(&run.source))
            .flatten()
            .map(|source| source.text.clone()),
    }
}

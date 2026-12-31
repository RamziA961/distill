//! `distill/status`: the current state of the open object, its model and the steps of its
//! pipeline.

use std::path::Path;

use bevy::{
    camera::primitives::Aabb,
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    ecs::{query::QueryData, system::SystemParam},
    prelude::*,
};
use bevy_remote::BrpResult;
use distill_bevy::{
    FieldSource, GridRoom, Pipeline, PipelineStatus as RunStatus, PipelineStep, ScriptModules,
    ScriptSource, Scripts, SdfData, SdfPipeline, StepError, StepKind, VoxelResolution,
};
use distill_gpu::ScriptError;
use distill_protocol::{
    Bounds, Coarsened, CompileError, Grid, ModelStatus, ModuleStatus, ObjectStatus, Parameter,
    PipelineStatus, Sides, Status, StatusParams, StepStatus,
};
use serde_json::Value;

use super::{answer, parse};
use crate::{
    lengths,
    object::{History, OpenObject, operation},
    warnings::Warning,
};

/// The components of the model's entity that the status reads.
#[derive(QueryData)]
pub(super) struct Model {
    pipeline: &'static SdfPipeline,
    run: Option<&'static RunStatus>,
    /// What the steps start from, once a mesh is ready to be voxelized.
    source: Option<&'static FieldSource>,
    /// The bounds of the mesh itself, or of the work box. They are not scaled, because the
    /// entity's transform only scales it for the view.
    bounds: Option<&'static Aabb>,
    sdf: Option<&'static SdfData>,
    room: Option<&'static GridRoom>,
    coarsened: Option<&'static distill_bevy::Coarsened>,
}

/// The pipelines and scripts, and what has been compiled.
#[derive(SystemParam)]
pub(super) struct Sources<'w> {
    pipelines: Res<'w, Assets<Pipeline>>,
    sources: Res<'w, Assets<ScriptSource>>,
    modules: Res<'w, Assets<ScriptModules>>,
    scripts: Res<'w, Scripts>,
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
    let warnings = model.as_ref().map_or_else(Vec::new, |model| {
        let pipeline = sources.pipelines.get(&model.pipeline.pipeline);
        let steps = pipeline.map_or(0, |pipeline| pipeline.steps.len());
        Warning::of(model.room, model.coarsened, *resolution, model.run, steps)
    });
    answer(Status {
        object: (object.as_ref()).map(|object| object_status(object, &history, &sources)),
        model: model
            .as_ref()
            .and_then(|model| model_status(model, &warnings)),
        pipeline: (model.as_ref())
            .map(|model| pipeline_status(model, object.as_deref(), &warnings, &sources, scripts)),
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
        unsaved: object.unsaved(&sources.pipelines, &sources.sources, &sources.modules),
        undo: history.to_undo().map(|entry| entry.change.clone()),
        redo: history.to_redo().map(|entry| entry.change.clone()),
    }
}

fn model_status(model: &ModelItem, warnings: &[Warning]) -> Option<ModelStatus> {
    let bounds = model.bounds?;
    let (min, max) = (Vec3::from(bounds.min()), Vec3::from(bounds.max()));
    Some(ModelStatus {
        bounds: Bounds::new(min.to_array(), max.to_array()),
        work_box: match model.source {
            Some(FieldSource::Blank(work_box)) => Some(work_box.side()),
            _ => None,
        },
        grid: model.sdf.map(|sdf| grid_status(sdf, model, warnings)),
    })
}

fn grid_status(sdf: &SdfData, model: &ModelItem, warnings: &[Warning]) -> Grid {
    let bounds = sdf.grid.bounds();
    let room = model.room.and_then(GridRoom::applied).unwrap_or_default();
    let mut grid = Grid {
        min: bounds.min.to_array(),
        max: bounds.max.to_array(),
        resolution: sdf.grid.resolution.to_array(),
        voxel_size: sdf.grid.voxel_size,
        room: Sides {
            low: room.low.to_array(),
            high: room.high.to_array(),
        },
        cut: Vec::new(),
        parts_may_be_missing_past: Vec::new(),
        coarsened: None,
    };
    let names = |sides: &[&str]| sides.iter().map(ToString::to_string).collect();
    for warning in warnings {
        match warning {
            Warning::CutOff(sides) => grid.cut = names(sides),
            Warning::MayGoOn(sides) => grid.parts_may_be_missing_past = names(sides),
            &Warning::Coarser {
                used,
                set,
                bricks,
                most,
            } => {
                grid.coarsened = Some(Coarsened {
                    resolution_set: set,
                    resolution_used: used,
                    bricks,
                    most_bricks: most,
                });
            }
            // The pipeline or its steps have these.
            Warning::Broken { .. } | Warning::Holes(_) => {}
        }
    }
    grid
}

fn pipeline_status(
    model: &ModelItem,
    object: Option<&OpenObject>,
    warnings: &[Warning],
    sources: &Sources,
    with_scripts: bool,
) -> PipelineStatus {
    let run = model.run;
    let pipeline = sources.pipelines.get(&model.pipeline.pipeline);
    let steps = pipeline.map_or(&[][..], |pipeline| &pipeline.steps);
    PipelineStatus {
        settled: run.is_some_and(RunStatus::is_settled),
        steps: steps
            .iter()
            .enumerate()
            .map(|(index, step)| StepStatus {
                step_error: run
                    .and_then(|run| run.step_error(index))
                    // `compile_error` says more.
                    .filter(|error| !matches!(error, StepError::DoesNotCompile))
                    .map(ToString::to_string),
                leaked: warnings.iter().any(|warning| warning.is_holes_after(index)),
                ..step_status(step, sources, with_scripts)
            })
            .collect(),
        modules: object.map_or_else(Vec::new, |object| modules(object, sources, with_scripts)),
        preview: model.pipeline.preview,
        outdated: (warnings.iter()).any(|warning| matches!(warning, Warning::Broken { .. })),
        error: run.and_then(RunStatus::error).map(ToString::to_string),
        steepness: model.sdf.map_or(1.0, |sdf| sdf.steepness),
    }
}

/// The status of each module of `object`.
fn modules(object: &OpenObject, sources: &Sources, with_text: bool) -> Vec<ModuleStatus> {
    let Some(texts) = sources.modules.get(object.modules()) else {
        return Vec::new();
    };
    let compiled = sources.scripts.modules(object.modules());
    let modules = texts.0.iter().map(|(name, text)| {
        let known = compiled.and_then(|compiled| compiled.parameters(name));
        let declared = distill_gpu::read_parameters(text, known.unwrap_or_default());
        let error = compiled.and_then(|compiled| compiled.error(name));
        ModuleStatus {
            name: name.clone(),
            compile_error: error.map(compile_error),
            parameters: declared.iter().map(parameter).collect(),
            text: with_text.then(|| text.clone()),
        }
    });
    modules.collect()
}

fn compile_error(error: &ScriptError) -> CompileError {
    CompileError {
        message: match error {
            // The status has the mistake once, at that module.
            ScriptError::Module { name, .. } => {
                format!("it uses module `{name}`, which does not compile")
            }
            _ => error.to_string(),
        },
        line: error.location().map(|location| location.line),
    }
}

/// The description of `parameter` for clients.
fn parameter(parameter: &distill_gpu::Parameter) -> Parameter {
    Parameter {
        name: parameter.name.clone(),
        ty: parameter.ty.to_string(),
        value: parameter.default,
        unit: parameter.unit.map(lengths::value_unit_for_client),
        formula: parameter.formula.clone(),
        required: parameter.required,
        choices: parameter.choices.clone(),
        min: parameter.limits.min,
        max: parameter.limits.max,
    }
}

/// The status of `step` and its script, without what its last run found.
fn step_status(step: &PipelineStep, sources: &Sources, with_script: bool) -> StepStatus {
    let source = match &step.kind {
        StepKind::Script(source) => source,
        StepKind::BuiltIn(built_in) => {
            let parameters = operation::parameters(built_in);
            return StepStatus {
                name: step.name.clone(),
                enabled: step.enabled,
                parameters: parameters.iter().map(parameter).collect(),
                built_in: Some(operation::for_client(built_in.operation())),
                ..default()
            };
        }
    };
    let compiled = sources.scripts.get(source);
    let script = compiled.and_then(|compiled| compiled.script());
    let known = script.map_or(&[][..], |script| script.parameters());
    let text = sources.sources.get(source).map(|source| &source.text);
    let declared = text.map_or_else(Vec::new, |text| distill_gpu::read_parameters(text, known));
    StepStatus {
        name: step.name.clone(),
        enabled: step.enabled,
        built_in: None,
        compile_error: compiled
            .and_then(|compiled| compiled.error())
            .map(compile_error),
        step_error: None,
        leaked: false,
        parameters: declared.iter().map(parameter).collect(),
        script: with_script
            .then(|| sources.sources.get(source))
            .flatten()
            .map(|source| source.text.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mistake itself is told once, at the module.
    #[test]
    fn a_step_only_names_the_module_that_stops_it() {
        let wheel = [("wheel".to_string(), "fn rim() {".to_string())];
        let modules = distill_gpu::Modules::compile(&wheel.into());
        let step =
            "import object::wheel::rim;\nfn sdf(p: vec3<f32>, d: f32) -> f32 { return rim(); }";
        let error = distill_gpu::Script::compile_with(step, &modules).unwrap_err();
        let expected = CompileError {
            message: "it uses module `wheel`, which does not compile".into(),
            line: None,
        };
        assert_eq!(compile_error(&error), expected);
        let own = compile_error(modules.error("wheel").unwrap());
        assert_eq!(own.line, Some(1));
    }
}

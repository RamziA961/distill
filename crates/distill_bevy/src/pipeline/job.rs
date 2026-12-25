//! Recording a run on the GPU, in the render world: its steps, in order, spread over frames
//! as they are long, then the checks of what they wrote.

use std::{collections::HashMap, sync::Arc};

use bevy::{
    ecs::system::{
        SystemParamItem,
        lifetimeless::{Read, SRes, SResMut},
    },
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        renderer::{RenderDevice, RenderQueue},
    },
};
use distill_core::SdfGrid;
use distill_gpu::{
    Band, BrickTally, FaceCheck, FaceProbe, ScriptError, SparseSdf, SteepnessCheck, SteepnessProbe,
    StepCounts,
};

use super::{
    fields::{Field, RunFields, schedule},
    outputs::{Asked, StepOutputs},
    wanted::Wanted,
};
use crate::{
    VoxelizedSdf,
    render_jobs::{Encoder, RecordJobs, RenderJob, add_render_jobs},
    sdf::{FieldHandle, FieldId, Replay, SparseFields, StepRecipe},
    slabs::{Slabs, record_steps},
    steps::{GpuSteps, SharedSteps, StepProgram, StepsWork},
};

pub(super) struct RunJobPlugin;

impl Plugin for RunJobPlugin {
    fn build(&self, app: &mut App) {
        add_render_jobs::<Run>(app);
    }

    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        let device = render_app.world().resource::<RenderDevice>().clone();
        render_app.init_resource::<SparseFields>().add_systems(
            Render,
            // Before any job takes the fields it reads, or adds those it writes.
            forget_fields
                .after(RenderSystems::PrepareAssets)
                .before(RecordJobs)
                .before(RenderSystems::Render),
        );
        let steps_unavailable = match GpuSteps::new(&device) {
            Ok(steps) => {
                render_app.insert_resource(SharedSteps(Arc::new(steps)));
                false
            }
            Err(error) => {
                error!("Cannot build what runs steps; no pipeline will run: {error}");
                true
            }
        };
        match FaceCheck::new(device.wgpu_device()) {
            Ok(check) => {
                render_app.insert_resource(GpuFaceCheck(check));
            }
            Err(error) => {
                error!("Cannot build the check of a result's faces; grids will not grow: {error}");
            }
        }
        match SteepnessCheck::new(device.wgpu_device()) {
            Ok(check) => {
                render_app.insert_resource(GpuSteepnessCheck(check));
            }
            Err(error) => {
                error!(
                    "Cannot build the measure of a field's steepness; the preview will trust \
                     every field as a distance: {error}"
                );
            }
        }
        if steps_unavailable {
            app.insert_resource(StepsUnavailable);
        }
    }
}

/// Forgets the sparse fields no handle names any more, as a new grid or a step previewed
/// in place of another leaves them.
fn forget_fields(mut fields: ResMut<SparseFields>) {
    fields.forget_dropped();
}

/// In the main world when what runs steps could not be built on the GPU: no step runs, and
/// each pipeline's result is its voxelized mesh.
#[derive(Resource)]
pub(super) struct StepsUnavailable;

/// A run the main world wants, until the render world reports back.
#[derive(Component, Clone)]
pub(super) struct PendingRun {
    pub(super) grid: SdfGrid,
    /// Whether to check the result's faces: only for an entity whose grid makes room.
    check_faces: bool,
    pub(super) passes: Vec<Pass>,
    /// What each step computes.
    pub(super) recipe: Arc<[StepRecipe]>,
    /// The pipeline's result: the last step's, or the voxelized mesh without steps.
    pub(super) result: FieldHandle,
    /// The step whose output it keeps for the preview, and the field.
    pub(super) preview: Option<(usize, FieldHandle)>,
    /// The fields it keeps, by the step whose output each holds, for reading back.
    pub(super) kept: Vec<(usize, FieldId)>,
    /// The field steps between write, if any does.
    pub(super) scratch: Option<FieldHandle>,
    /// The fields it keeps, to measure how steep they are.
    pub(super) measure: Vec<FieldId>,
    /// The voxelized mesh the pipeline starts from, and how far from its surface it holds
    /// values in bricks.
    pub(super) source: FieldHandle,
    pub(super) source_band: Band,
    /// Which run this is, as [`StepOutputs::generation`] counts them.
    pub(super) generation: u64,
    /// The bricks each step's output holds, within the budget and what the GPU holds.
    pub(super) capacity: u32,
}

impl PendingRun {
    /// A run of `wanted`'s steps from the mesh `voxelized`, giving what `asked` says into
    /// fields of `outputs`, which counts it: each with room for the bricks `expected` of it,
    /// if known, and at most `most_bricks`.
    pub(super) fn new(
        wanted: &Wanted,
        asked: &Asked,
        voxelized: &VoxelizedSdf,
        outputs: &mut StepOutputs,
        expected: Option<u32>,
        most_bricks: u32,
        check_faces: bool,
    ) -> Self {
        let grid = voxelized.grid;
        let source = voxelized.field.clone();
        let source_band = voxelized.exact_band();
        let recipe: Arc<[StepRecipe]> = (wanted.steps.iter().zip(&asked.bands))
            .map(|((_, plan), band)| Some((plan.program()?.clone(), *band)))
            .collect();

        let schedule = schedule(&wanted.running(), asked.preview);
        let fields = RunFields::take(&schedule, source.clone(), &mut outputs.spare);
        // Each pass reads what the one before wrote, the first the voxelized mesh.
        let mut input_band = source_band;
        let passes = schedule
            .iter()
            .map(|&(step, input, output)| {
                let (program, band) = recipe[step].clone().expect("only steps that run run");
                Pass {
                    step,
                    program,
                    band,
                    input: fields.get(input).id(),
                    input_band: std::mem::replace(&mut input_band, band),
                    output: fields.get(output).clone(),
                }
            })
            .collect();

        let last = schedule.last().map(|&(step, ..)| step);
        let result = match last {
            Some(_) => fields.get(Field::Result).clone(),
            None => source.clone(),
        };
        let preview = (asked.preview).map(|step| (step, fields.get(Field::Preview).clone()));
        let kept: Vec<(usize, FieldId)> = (last.map(|step| (step, result.id())).into_iter())
            .chain(preview.as_ref().map(|(step, field)| (*step, field.id())))
            .collect();

        let capacity = (outputs.capacity)
            .max(expected)
            .unwrap_or_else(|| voxelized.first_capacity())
            .clamp(1, most_bricks);
        outputs.asked_capacity = capacity;
        Self {
            grid,
            check_faces,
            passes,
            recipe,
            result,
            preview,
            measure: kept.iter().map(|&(_, field)| field).collect(),
            scratch: fields.scratch,
            generation: outputs.start_run(kept.iter().map(|&(_, field)| field)),
            kept,
            source,
            source_band,
            capacity,
        }
    }
}

/// A step of a run.
#[derive(Clone)]
pub(super) struct Pass {
    pub(super) step: usize,
    program: Arc<StepProgram>,
    /// How far from its surface its output holds values in bricks.
    pub(super) band: Band,
    input: FieldId,
    /// How far from its surface its input holds values in bricks.
    input_band: Band,
    /// Held while the run is, so the field it writes is not forgotten meanwhile.
    output: FieldHandle,
}

/// Running an entity's [`PendingRun`]: its passes, in order, spread over frames as they are
/// long.
pub(super) struct Run;

/// What the main world hears once a run is submitted.
pub(super) struct RunDone {
    /// The fields it kept, by the step whose output each holds.
    pub(super) kept: Vec<(usize, Arc<SparseSdf>)>,
    /// Steps the GPU refused, which passed their input through instead.
    pub(super) errors: Vec<(usize, ScriptError)>,
    /// The check of the result's faces, if one was asked for, to read back once submitted.
    pub(super) faces: Option<FaceProbe>,
    /// How steep each field the run wrote is, to read back once submitted, with the fields.
    pub(super) steepness: Option<(SteepnessProbe, Vec<FieldId>)>,
    /// What each step asked for and found, in the order they ran, to read back once
    /// submitted.
    pub(super) count: StepCounts,
    /// How it computed its steps' outputs, to compute again those it did not keep.
    pub(super) replay: Replay,
    /// The voxelized mesh's field and each it kept.
    pub(super) fields: HashMap<FieldId, Arc<SparseSdf>>,
}

pub(super) struct RunJob {
    passes: Vec<Pass>,
    grid: SdfGrid,
    check_faces: bool,
    result: FieldId,
    source: FieldId,
    source_band: Band,
    kept: Vec<(usize, FieldId)>,
    measure: Vec<FieldId>,
    capacity: u32,
    /// What is recorded so far, until all of it is.
    recording: Option<Recording>,
}

/// A run partly recorded: its slabs' items are those of its passes' work.
struct Recording {
    slabs: Slabs,
    work: StepsWork,
    /// What each pass writes.
    outputs: Vec<Arc<SparseSdf>>,
    tally: BrickTally,
    /// Steps the GPU refused, which passed their input through instead.
    errors: Vec<(usize, ScriptError)>,
}

/// The render world's check of a result's faces.
#[derive(Resource)]
pub(super) struct GpuFaceCheck(FaceCheck);

/// The render world's measure of how steep a field is.
#[derive(Resource)]
pub(super) struct GpuSteepnessCheck(SteepnessCheck);

impl RenderJob for Run {
    type Request = Read<PendingRun>;
    type Filter = ();
    /// A run asked for later replaces one not yet extracted.
    type Key = u64;
    type Job = RunJob;
    type Done = RunDone;
    type Param = (
        Option<SRes<GpuFaceCheck>>,
        Option<SRes<GpuSteepnessCheck>>,
        SResMut<SparseFields>,
        Option<SRes<SharedSteps>>,
        SRes<RenderQueue>,
    );

    const LABEL: &'static str = "distill pipeline";

    fn key(run: &&PendingRun) -> u64 {
        run.generation
    }

    fn job(run: &PendingRun) -> RunJob {
        RunJob {
            passes: run.passes.clone(),
            grid: run.grid,
            check_faces: run.check_faces,
            result: run.result.id(),
            source: run.source.id(),
            source_band: run.source_band,
            kept: run.kept.clone(),
            measure: run.measure.clone(),
            capacity: run.capacity,
            recording: None,
        }
    }

    fn record(
        job: &mut RunJob,
        (face_check, steepness_check, fields, steps, queue): &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<RunDone> {
        // Without it, `queue_runs` plans no pass.
        let steps = steps.as_ref().map(|steps| steps.0.clone());
        // Not before the voxelizer has given the mesh's field.
        let source_field = fields.get(job.source)?.clone();
        let capacity = job.capacity;
        if !job.passes.is_empty() && steps.is_none() {
            return None;
        }
        if job.recording.is_none() {
            let programs = job.passes.iter().map(|pass| &pass.program);
            if let Some(steps) = &steps
                && !steps.are_built(device, programs)
            {
                return None;
            }
            job.recording = Some(job.plan(steps.as_deref(), device, fields));
        }
        let Recording {
            slabs,
            work,
            outputs,
            tally,
            ..
        } = job.recording.as_mut().expect("made above");
        let recorded = record_steps(slabs, work, device, queue, encoder, |commands, pass| {
            tally.record(commands, &outputs[pass]);
        });
        if !recorded {
            return None;
        }
        let Recording { tally, errors, .. } = job.recording.take().expect("made above");
        let field = |id: FieldId| fields.get(id).cloned();
        let result = field(job.result).filter(|_| job.check_faces);
        let faces = (face_check.as_ref().zip(result))
            .map(|(check, result)| check.0.record(device.wgpu_device(), encoder.get(), &result));
        let steepness = steepness_check.as_ref().and_then(|check| {
            let measured: Option<Vec<_>> = job.measure.iter().map(|&id| field(id)).collect();
            let measured = measured?;
            let measured: Vec<&SparseSdf> = measured.iter().map(|field| &**field).collect();
            let probe = check
                .0
                .record(device.wgpu_device(), encoder.get(), &measured)?;
            Some((probe, job.measure.clone()))
        });
        Some(RunDone {
            faces,
            steepness,
            kept: (job.kept.iter())
                .map(|&(step, id)| Some((step, field(id)?)))
                .collect::<Option<_>>()
                .expect("written by a pass, or the voxelized mesh's"),
            errors,
            count: tally.finish(),
            fields: std::iter::once(job.source)
                .chain(job.kept.iter().map(|&(_, id)| id))
                .filter_map(|id| Some((id, field(id)?)))
                .collect(),
            replay: Replay {
                source: source_field,
                source_band: job.source_band,
                steps,
                capacity,
            },
        })
    }
}

impl RunJob {
    /// Its passes' work, by `steps`, without which it has none, none of it recorded yet. The
    /// mesh's field is one of `fields`, and those the passes write join them.
    fn plan(
        &self,
        steps: Option<&GpuSteps>,
        device: &RenderDevice,
        fields: &mut SparseFields,
    ) -> Recording {
        let mut errors = Vec::new();
        let mut outputs = Vec::new();
        let mut work = Vec::new();
        for pass in &self.passes {
            let steps = steps.expect("no pass is planned without them");
            let input = (fields.get(pass.input))
                .expect("the mesh's, or written by the pass before")
                .clone();
            let output = pass.output_field(device, fields, &self.grid, self.capacity);
            let (step, error) = steps.work(
                device,
                &pass.program,
                input.banded(pass.input_band),
                output.banded(pass.band),
            );
            // Checked before it got here, so an error is the GPU refusing the script, which
            // passes its input through.
            errors.extend(error.map(|error| (pass.step, error)));
            work.push(step);
            outputs.push(output);
        }
        let work = StepsWork::new(work);
        Recording {
            slabs: Slabs::of_steps(work.items()),
            work,
            outputs,
            tally: BrickTally::new(device.wgpu_device(), self.passes.len() as u32),
            errors,
        }
    }
}

impl Pass {
    /// The field it writes. Made exactly as large as the run says, so a step computed again
    /// gives the bricks it did here; and one so made is written again, not made anew.
    fn output_field(
        &self,
        device: &RenderDevice,
        fields: &mut SparseFields,
        grid: &SdfGrid,
        capacity: u32,
    ) -> Arc<SparseSdf> {
        let made = fields
            .get(self.output.id())
            .filter(|field| field.grid() == grid && field.asked_capacity() == capacity);
        if let Some(field) = made {
            return field.clone();
        }
        let field = SparseSdf::new(device.wgpu_device(), grid, capacity)
            .expect("capacities are kept within what the GPU holds");
        let field = Arc::new(field);
        fields.insert(&self.output, field.clone());
        field
    }
}

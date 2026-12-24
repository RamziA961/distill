//! Runs each entity's pipeline in the render world, from its voxelized mesh to its SDF.
//!
//! Every run computes every step from the voxelized mesh: steps are cheap beside
//! voxelizing, and a run that starts from nothing it did not make cannot be thrown off by
//! another, dropped or still on its way. A run keeps only the result, and the output the
//! preview shows when that is another step's: its steps write the result and one scratch
//! field in turn, so it writes two or three fields however many steps it has. A long run is
//! spread over frames, so it writes fields nothing shows, which take the shown ones' place
//! once it is done; a change made meanwhile runs after it. Other
//! steps' outputs are computed again when read ([`crate::SdfData::read_back_at`]). A step
//! switched off passes its input through without a pass of its own. The mesh is voxelized
//! again only when its grid changes, as the room its steps need does.
//!
//! Fields are sparse, held in the render world's [`crate::SparseFields`] and named in the
//! main world by a [`crate::FieldHandle`] each. Each step's output has a pool of bricks
//! the main world sizes, at first from the voxelized mesh's: a run whose steps need more is
//! run again with room for them, once their counts come back, and a mesh whose steps need
//! more than the brick budget is voxelized coarser. Each field holds its values in bricks
//! about its surface and at the depths the step after it is measured to read, as its
//! entity's `StepReads` keep them, the voxelized mesh too, through its [`MeshBand`]; so a
//! step reads exact values in one run, or, should it read others than measured, the next. After
//! each run, a check of the result's faces says whether the result reaches the grid's
//! edge.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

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
    Band, BrickTally, Depths, FaceCheck, FaceProbe, Script, ScriptError, SparseSdf, SteepnessCheck,
    SteepnessProbe, StepCount, StepCounts,
};

use super::reads::{StepRead, StepReads};
use super::{Pipeline, SdfPipeline};
use crate::{
    Coarsened, GridRoom, MAX_MARCH_STEEPNESS, MeshBand, ScriptSource, ScriptSystems, Scripts,
    VoxelizationSystems, VoxelizedSdf,
    render_jobs::{Encoder, JobsDone, RecordJobs, RenderJob, add_render_jobs},
    sdf::{FieldHandle, FieldId, GpuSteps, Replay, SdfData, SharedSteps, SparseFields, StepRecipe},
    slabs::{Slabs, record_slabs},
    voxelization::BrickLimit,
};

/// Why a step, or the pipeline, could not run. A step that cannot run passes its input
/// through.
#[derive(Clone, Debug, thiserror::Error)]
pub enum StepError {
    #[error("the pipeline could not be loaded; see the log")]
    PipelineNotLoaded,
    #[error("the script could not be loaded; see the log")]
    ScriptNotLoaded,
    /// The script's compile error is in [`crate::Scripts`].
    #[error("no version of the script compiles")]
    NoVersionCompiles,
    #[error(transparent)]
    Script(#[from] ScriptError),
    /// What runs steps could not be built on this GPU; the error is in the log.
    #[error("no step can run on this GPU; see the log")]
    Unavailable,
}

/// In the main world when what runs steps could not be built on the GPU: no step runs, and
/// each pipeline's result is its voxelized mesh.
#[derive(Resource)]
struct StepsUnavailable;

/// How an entity's pipeline went.
#[derive(Component, Debug, Default)]
pub struct PipelineStatus {
    /// The keys of the run last asked for, one per step.
    requested: Option<Vec<StepKey>>,
    /// Why the pipeline itself could not run, if it could not.
    error: Option<StepError>,
    /// Why each step could not run, by step.
    steps: Vec<Option<StepError>>,
    /// Whether each step's surface still reached past its bricks after its rounds, by
    /// step, as the latest run's counts found; empty until they are back.
    leaked: Vec<bool>,
    /// Whether the SDF is what the pipeline now asks for; see [`Self::is_settled`].
    settled: bool,
}

impl PipelineStatus {
    /// Why the pipeline could not run at all, if it could not. The SDF is then the
    /// voxelized mesh.
    pub fn error(&self) -> Option<&StepError> {
        self.error.as_ref()
    }

    /// Why step `step` could not run with its values, if it could not; it passes its input
    /// through. Compile errors are in [`crate::Scripts`]: a script that does not compile
    /// keeps running its last version that did.
    pub fn step_error(&self, step: usize) -> Option<&StepError> {
        self.steps.get(step)?.as_ref()
    }

    /// Whether step `step`'s surface still reached past its bricks after the rounds that
    /// give it more, in the latest run whose counts are back. Its output's values there
    /// are its cells' corners interpolated, so the surface may have holes or sit off where
    /// it is finer than a cell.
    pub fn leaked(&self, step: usize) -> bool {
        self.leaked.get(step).copied().unwrap_or(false)
    }

    /// Whether the SDF is what the pipeline now asks for: the mesh is voxelized, every
    /// enabled step's script has compiled its current text (or failed to), and the last
    /// run asked for is done. A change to the pipeline, a script or a value unsettles it
    /// until its run is done, a frame or more later.
    pub fn is_settled(&self) -> bool {
        self.settled
    }
}

/// Sets whether `status` is settled, marking it changed only if that changes, as it is
/// asked every frame.
pub(super) fn settle(status: &mut Mut<PipelineStatus>, settled: bool) {
    if status.settled != settled {
        status.settled = settled;
    }
}

/// What a step computes, compared to decide whether it must run again.
#[derive(Clone, Debug, PartialEq, Hash)]
enum StepKey {
    /// Passes its input through: switched off, or unable to run.
    Pass,
    Script {
        script: AssetId<ScriptSource>,
        revision: u64,
        /// Values by bit pattern, so a NaN compares equal to itself and does not rerun.
        values: Vec<(String, u64)>,
    },
}

/// A step's script and its values.
pub(super) type StepScript = (Arc<Script>, Vec<(String, f64)>);

/// What an entity's pipeline should compute now.
pub(super) struct Wanted {
    /// Why the pipeline itself cannot run, if it cannot.
    error: Option<StepError>,
    /// Each step's key and plan.
    steps: Vec<(StepKey, StepPlan)>,
}

impl Wanted {
    /// A number that changes whenever what the steps compute does.
    pub(super) fn fingerprint(&self) -> u64 {
        fingerprint(self.steps.iter().map(|(key, _)| key))
    }

    /// How many steps run.
    pub(super) fn running(&self) -> usize {
        self.steps
            .iter()
            .filter(|(_, plan)| matches!(plan, StepPlan::Run { .. }))
            .count()
    }

    /// The script and values of each step that runs, in order.
    pub(super) fn scripts(&self) -> Vec<StepScript> {
        self.steps
            .iter()
            .filter_map(|(_, plan)| match plan {
                StepPlan::Pass(_) => None,
                StepPlan::Run { script, values } => Some((script.clone(), values.clone())),
            })
            .collect()
    }
}

/// A number that changes whenever `keys`, what the steps compute, do.
fn fingerprint<'a>(keys: impl IntoIterator<Item = &'a StepKey>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    for key in keys {
        key.hash(&mut hasher);
    }
    hasher.finish()
}

/// What a step does, and why not if it passes its input through.
enum StepPlan {
    Pass(Option<StepError>),
    Run {
        script: Arc<Script>,
        values: Vec<(String, f64)>,
    },
}

/// A field a run reads or writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    /// The voxelized mesh, which every run starts from.
    Mesh,
    /// The pipeline's result, which the last step that runs writes.
    Result,
    /// What steps between write, in turn with the result.
    Scratch,
    /// The output of the step the preview shows, when that is not the result.
    Preview,
}

/// What the preview shows: the result, the voxelized mesh before any step that runs, or
/// the output of step `0`, which runs, kept in a field of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Result,
    Mesh,
    Step(usize),
}

/// What the preview shows of `preview`, the step it asks for, given which steps run: the
/// output of the last step up to it that runs.
fn shown(running: &[bool], preview: Option<usize>) -> Shown {
    let Some(preview) = preview.filter(|&step| step < running.len()) else {
        return Shown::Result;
    };
    let last = |end: usize| (0..end).rev().find(|&step| running[step]);
    match last(preview + 1) {
        None => Shown::Mesh,
        Some(step) if Some(step) == last(running.len()) => Shown::Result,
        Some(step) => Shown::Step(step),
    }
}

/// Each step that runs, in order, with the field it reads and the field it writes: from
/// the voxelized mesh, `preview`'s output into [`Field::Preview`], the last into
/// [`Field::Result`], and the steps between into the result and [`Field::Scratch`] in
/// turn, so that none writes the field it reads.
fn plan(running: &[bool], preview: Option<usize>) -> Vec<(usize, Field, Field)> {
    let steps: Vec<usize> = (0..running.len()).filter(|&step| running[step]).collect();
    // From the last back: each writes what the one after does not read from it.
    let mut outputs = vec![Field::Result; steps.len()];
    for index in (0..steps.len().saturating_sub(1)).rev() {
        outputs[index] = if Some(steps[index]) == preview {
            Field::Preview
        } else if outputs[index + 1] == Field::Result {
            Field::Scratch
        } else {
            Field::Result
        };
    }
    let inputs = std::iter::once(Field::Mesh).chain(outputs.iter().copied());
    steps
        .into_iter()
        .zip(inputs)
        .zip(outputs.iter().copied())
        .map(|((step, input), output)| (step, input, output))
        .collect()
}

/// The fields an entity's runs write, and how steep they are.
#[derive(Component, Default)]
struct StepOutputs {
    /// The grid the fields are for; a new grid needs new fields.
    grid: Option<SdfGrid>,
    /// The result of the last run heard of, if a step wrote it.
    result: Option<FieldHandle>,
    /// Fields nothing shows or reads, for the next run to write: a run is spread over
    /// frames, so it never writes one that is shown. Let go of once settled.
    spare: Vec<FieldHandle>,
    /// Fields the last run heard of replaced, or wrote on its way, spare once nothing shows
    /// them.
    released: Vec<FieldHandle>,
    /// Which steps run, as last asked for.
    running: Vec<bool>,
    /// The step whose output the last run asked for kept for the preview.
    requested_preview: Option<usize>,
    /// The step whose output the preview field holds after the last run heard of, and
    /// the field.
    previewed: Option<(usize, FieldHandle)>,
    /// The voxelized mesh the last run heard of started from, on the SDF's grid: the mesh
    /// being voxelized again may be half written, or on another grid.
    mesh: Option<FieldHandle>,
    /// How steep each field a step wrote is, as last measured, which the status reports.
    /// The voxelized mesh is a true distance, so it is not measured.
    steepness: HashMap<FieldId, f32>,
    /// The fields a run has been asked to write since they were last measured, whose
    /// measure says nothing of what they now hold. The preview marches them as carefully
    /// as any field until a measure of what they hold comes back.
    unmeasured: HashSet<FieldId>,
    /// Counts the runs asked for, so a measure can be told from one of an older run.
    generation: u64,
    /// The run that last wrote each field, by its generation.
    written: HashMap<FieldId, u64>,
    /// Measures of how steep the fields runs wrote are, on their way back from the GPU,
    /// each with its run's generation and the fields in the order it measures them.
    measuring: Vec<(u64, SteepnessProbe, Vec<FieldId>)>,
    /// The bricks a step's output may hold, once a run has needed more than the first
    /// guess.
    capacity: Option<u32>,
    /// The bricks each step's output of the last run asked for held.
    asked_capacity: u32,
    /// What each step of the runs asked for and found, on its way back from the GPU.
    counting: Vec<Counting>,
    /// How far from its surface each step's output held values in bricks in the last run
    /// asked for, by step.
    requested_bands: Vec<Band>,
}

impl StepOutputs {
    /// Takes how steep `fields`, written by run `generation`, are: `None` where they could
    /// not be measured. Only a measure of what a field holds now counts.
    fn measured(&mut self, generation: u64, fields: &[FieldId], found: Option<Vec<f32>>) {
        for (index, field) in fields.iter().enumerate() {
            if self.written.get(field) != Some(&generation) {
                continue;
            }
            // Not measured: left marched as carefully as any field, and reported as last
            // measured.
            if let Some(&steepness) = found.as_ref().and_then(|found| found.get(index)) {
                self.steepness.insert(*field, steepness);
                self.unmeasured.remove(field);
            }
        }
    }
}

/// What each step of a run asked for and found, on its way back from the GPU.
struct Counting {
    /// Which run it was, as [`StepOutputs::generation`] counts them.
    generation: u64,
    /// The bricks each step's output could hold.
    capacity: u32,
    counts: StepCounts,
    /// The steps counted, in the order they are, each with the band its output held.
    steps: Vec<(usize, Band)>,
}

/// A run the main world wants, until the render world reports back.
#[derive(Component, Clone)]
struct PendingRun {
    grid: SdfGrid,
    /// Whether to check the result's faces: only for an entity whose grid makes room.
    check_faces: bool,
    passes: Vec<Pass>,
    /// What each step computes.
    recipe: Arc<[StepRecipe]>,
    /// The pipeline's result: the last step's, or the voxelized mesh without steps.
    result: FieldHandle,
    /// The step whose output it keeps for the preview, and the field.
    preview: Option<(usize, FieldHandle)>,
    /// The fields it keeps, by the step whose output each holds, for reading back.
    kept: Vec<(usize, FieldId)>,
    /// The field steps between write, if any does.
    scratch: Option<FieldHandle>,
    /// The fields it keeps, to measure how steep they are.
    measure: Vec<FieldId>,
    /// The voxelized mesh the pipeline starts from, and how far from its surface it holds
    /// values in bricks.
    source: FieldHandle,
    source_band: Band,
    /// Which run this is, as [`StepOutputs::generation`] counts them.
    generation: u64,
    /// The bricks each step's output holds, within the budget and what the GPU holds.
    capacity: u32,
}

#[derive(Clone)]
struct Pass {
    step: usize,
    script: Arc<Script>,
    values: Vec<(String, f64)>,
    /// How far from its surface its output holds values in bricks.
    band: Band,
    input: FieldId,
    /// How far from its surface its input holds values in bricks.
    input_band: Band,
    /// Held while the run is, so the field it writes is not forgotten meanwhile.
    output: FieldHandle,
}

/// Running an entity's [`PendingRun`]: its passes, in order, spread over frames as they are
/// long.
struct Run;

/// What the main world hears once a run is submitted.
struct RunDone {
    /// Which run it was, as [`StepOutputs::generation`] counts them.
    generation: u64,
    /// The fields it kept, by the step whose output each holds.
    kept: Vec<(usize, Arc<SparseSdf>)>,
    /// Steps the GPU refused, which passed their input through instead.
    errors: Vec<(usize, ScriptError)>,
    /// The check of the result's faces, if one was asked for, to read back once submitted.
    faces: Option<FaceProbe>,
    /// How steep each field the run wrote is, to read back once submitted, with the fields.
    steepness: Option<(SteepnessProbe, Vec<FieldId>)>,
    /// What each step asked for and found, in the order they ran, to read back once
    /// submitted.
    count: StepCounts,
    /// How it computed its steps' outputs, to compute again those it did not keep.
    replay: Replay,
    /// The voxelized mesh's field and each it kept.
    fields: HashMap<FieldId, Arc<SparseSdf>>,
}

struct RunJob {
    generation: u64,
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

/// A run partly recorded: its slabs' items are its passes.
struct Recording {
    slabs: Slabs,
    tally: BrickTally,
    /// Steps the GPU refused, which passed their input through instead.
    errors: Vec<(usize, ScriptError)>,
}

/// The render world's check of a result's faces.
#[derive(Resource)]
struct GpuFaceCheck(FaceCheck);

/// The render world's measure of how steep a field is.
#[derive(Resource)]
struct GpuSteepnessCheck(SteepnessCheck);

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
            generation: run.generation,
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
        let recording = job.recording.get_or_insert_with(|| Recording {
            slabs: Slabs::of_heavy(job.passes.len() as u32),
            tally: BrickTally::new(device.wgpu_device(), job.passes.len() as u32),
            errors: Vec::new(),
        });
        let Recording {
            slabs,
            tally,
            errors,
        } = recording;
        let recorded = record_slabs(slabs, device, queue, encoder, |commands, part, timer| {
            if let Some(timer) = timer {
                timer.begin(commands);
            }
            for pass in &job.passes[part.start as usize..part.end as usize] {
                let steps = steps.as_ref().expect("checked above");
                let input = fields
                    .get(pass.input)
                    .expect("the mesh's, or written by the pass before")
                    .clone();
                // Made exactly as large as the run says, so a step computed again gives the
                // bricks it did here; and one so made is written again, not made anew.
                let output = fields.get(pass.output.id()).filter(|field| {
                    *field.grid() == job.grid && field.asked_capacity() == capacity
                });
                let output = match output {
                    Some(output) => output.clone(),
                    None => {
                        let field = SparseSdf::new(device.wgpu_device(), &job.grid, capacity)
                            .expect("capacities are kept within what the GPU holds");
                        let field = Arc::new(field);
                        fields.insert(&pass.output, field.clone());
                        field
                    }
                };
                if let Err(error) = steps.run(
                    device,
                    commands,
                    &pass.script,
                    &pass.values,
                    &input,
                    pass.input_band,
                    &output,
                    pass.band,
                    Some(&mut *tally),
                ) {
                    // Checked before it got here, so this is the GPU refusing the script.
                    errors.push((pass.step, error));
                }
            }
            if let Some(timer) = timer {
                timer.end(commands);
                timer.resolve(commands);
            }
        });
        if !recorded {
            return None;
        }
        let Recording { tally, errors, .. } = job.recording.take().expect("made above");
        let field = |id: &FieldId| fields.get(*id).cloned();
        let faces = face_check
            .as_ref()
            .filter(|_| job.check_faces)
            .zip(field(&job.result))
            .map(|(check, result)| check.0.record(device.wgpu_device(), encoder.get(), &result));
        let steepness = steepness_check.as_ref().and_then(|check| {
            let measured: Vec<_> = job.measure.iter().map(field).collect::<Option<_>>()?;
            let measured: Vec<&SparseSdf> = measured.iter().map(|field| &**field).collect();
            let probe = check
                .0
                .record(device.wgpu_device(), encoder.get(), &measured)?;
            Some((probe, job.measure.clone()))
        });
        Some(RunDone {
            generation: job.generation,
            faces,
            steepness,
            kept: job
                .kept
                .iter()
                .map(|&(step, id)| Some((step, fields.get(id)?.clone())))
                .collect::<Option<_>>()
                .expect("written by a pass, or the voxelized mesh's"),
            errors,
            count: tally.finish(),
            fields: std::iter::once(job.source)
                .chain(job.kept.iter().map(|&(_, id)| id))
                .filter_map(|id| Some((id, fields.get(id)?.clone())))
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

pub(super) struct RunPlugin;

impl Plugin for RunPlugin {
    fn build(&self, app: &mut App) {
        add_render_jobs::<Run>(app);
        app.add_systems(
            Update,
            size_mesh_bands
                .after(ScriptSystems)
                // So the mesh's band follows how far a rough look finds its steps read.
                .after(super::room::read_rough_looks)
                // So a mesh is voxelized as deep as its first step reads.
                .before(VoxelizationSystems),
        );
        app.add_systems(
            Update,
            (
                forget_old_grid,
                add_sdf,
                queue_runs,
                receive_runs,
                read_steepness,
                read_counts,
                update_preview,
                release_fields,
            )
                .chain()
                .after(ScriptSystems)
                // In the same frame as a mesh is voxelized.
                .after(VoxelizationSystems),
        );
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

/// What an entity's pipeline should compute now, or `None` while the pipeline or a script
/// is still loading.
pub(super) fn wanted_steps(
    pipeline: Option<&SdfPipeline>,
    pipelines: &Assets<Pipeline>,
    scripts: &Scripts,
    sources: &Assets<ScriptSource>,
    asset_server: &AssetServer,
) -> Option<Wanted> {
    let Some(pipeline) = pipeline else {
        return Some(Wanted {
            error: None,
            steps: Vec::new(),
        });
    };
    let id = pipeline.pipeline.id();
    let Some(pipeline) = pipelines.get(id) else {
        if asset_server.load_state(id).is_loading() {
            return None;
        }
        return Some(Wanted {
            error: Some(StepError::PipelineNotLoaded),
            steps: Vec::new(),
        });
    };
    let mut steps = Vec::with_capacity(pipeline.steps.len());
    for step in &pipeline.steps {
        if !step.enabled {
            steps.push((StepKey::Pass, StepPlan::Pass(None)));
            continue;
        }
        let id = step.script.id();
        let compiled = scripts.get(id);
        let Some((revision, script)) = compiled.and_then(|compiled| compiled.latest()) else {
            let error = match compiled {
                // No version has compiled. Wait while one may soon: the script is loading,
                // or has loaded and compiles this frame.
                None if sources.contains(id) || asset_server.load_state(id).is_loading() => {
                    return None;
                }
                Some(_) => StepError::NoVersionCompiles,
                // It failed to load, or was removed.
                None => StepError::ScriptNotLoaded,
            };
            steps.push((StepKey::Pass, StepPlan::Pass(Some(error))));
            continue;
        };
        let values: Vec<_> = step.values.iter().map(|(n, v)| (n.as_str(), *v)).collect();
        if let Err(error) = script.check_values(&values) {
            steps.push((StepKey::Pass, StepPlan::Pass(Some(error.into()))));
            continue;
        }
        let key = StepKey::Script {
            script: id,
            revision,
            values: step
                .values
                .iter()
                .map(|(name, value)| (name.clone(), value.to_bits()))
                .collect(),
        };
        let plan = StepPlan::Run {
            script: script.clone(),
            values: step.values.clone(),
        };
        steps.push((key, plan));
    }
    Some(Wanted { error: None, steps })
}

/// Whether every enabled step's script has compiled its current text, or failed to: a
/// script edited this frame compiles in a later one, and until then the steps run its
/// last version.
fn scripts_compiled(
    pipeline: Option<&SdfPipeline>,
    pipelines: &Assets<Pipeline>,
    scripts: &Scripts,
    sources: &Assets<ScriptSource>,
    asset_server: &AssetServer,
) -> bool {
    let Some(pipeline) = pipeline.and_then(|pipeline| pipelines.get(&pipeline.pipeline)) else {
        return true;
    };
    pipeline
        .steps
        .iter()
        .filter(|step| step.enabled)
        .all(|step| match sources.get(&step.script) {
            Some(source) => scripts
                .get(&step.script)
                .is_some_and(|compiled| compiled.text() == source.text),
            None => !asset_server.load_state(&step.script).is_loading(),
        })
}

/// Gives each voxelized mesh an SDF, at first the voxelized mesh itself.
fn add_sdf(mut commands: Commands, voxelized: Query<(Entity, &VoxelizedSdf), Without<SdfData>>) {
    for (entity, voxelized) in voxelized.iter() {
        commands.entity(entity).insert((
            SdfData {
                grid: voxelized.grid,
                sdf: voxelized.field.clone(),
                preview: voxelized.field.clone(),
                steepness: 1.0,
                preview_steepness: 1.0,
                replay: None,
                fields: default(),
                recipe: Arc::new([]),
                kept: Vec::new(),
            },
            PipelineStatus::default(),
            StepOutputs::default(),
        ));
    }
}

/// Lets go of the fields of an entity whose mesh is to be voxelized again, on a grid grown
/// for its steps' room or coarsened or restored for their bricks, but for the one its
/// preview draws until the new grid's first run is back: the voxelized mesh's, the steps'
/// outputs, and those kept to compute them again. So while it is voxelized again the GPU
/// holds the new grid's fields and that one, not every field of both.
fn forget_old_grid(
    mut commands: Commands,
    mut removed: RemovedComponents<VoxelizedSdf>,
    mut query: Query<(&mut SdfData, &mut StepOutputs)>,
) {
    for entity in removed.read() {
        let Ok((mut sdf, mut outputs)) = query.get_mut(entity) else {
            continue;
        };
        let preview = sdf.preview.id();
        sdf.fields.retain(|id, _| *id == preview);
        sdf.replay = None;
        sdf.kept.clear();
        // Its handles name the old grid's fields, which the render world then forgets:
        // all but the one still shown, let go of once it no longer is.
        *outputs = StepOutputs {
            generation: outputs.generation,
            released: vec![sdf.preview.clone()],
            ..default()
        };
        // A run on the old grid not yet back is not wanted.
        commands.entity(entity).remove::<PendingRun>();
    }
}

/// What `queue_runs` reads and writes of each entity.
type RunState<'a> = (
    Entity,
    &'a VoxelizedSdf,
    &'a mut PipelineStatus,
    &'a mut StepOutputs,
    Option<&'a SdfPipeline>,
    Option<&'a PendingRun>,
    Option<&'a GridRoom>,
    Option<&'a mut StepReads>,
);

#[allow(clippy::too_many_arguments)]
fn queue_runs(
    mut commands: Commands,
    pipelines: Res<Assets<Pipeline>>,
    scripts: Res<Scripts>,
    sources: Res<Assets<ScriptSource>>,
    asset_server: Res<AssetServer>,
    limit: BrickLimit,
    unavailable: Option<Res<StepsUnavailable>>,
    mut query: Query<RunState>,
) {
    for (entity, voxelized, mut status, mut outputs, pipeline, pending, room, step_reads) in
        query.iter_mut()
    {
        if !voxelized.is_voxelized() {
            settle(&mut status, false);
            continue;
        }
        // A new grid: every step runs again, into fields of its size.
        if outputs.grid != Some(voxelized.grid) {
            let generation = outputs.generation;
            *outputs = StepOutputs {
                grid: Some(voxelized.grid),
                // The old grid's, still shown.
                released: std::mem::take(&mut outputs.released),
                generation,
                ..default()
            };
            status.requested = None;
        }
        let Some(wanted) = wanted_steps(pipeline, &pipelines, &scripts, &sources, &asset_server)
        else {
            settle(&mut status, false);
            continue;
        };
        let reads = reads_of(step_reads, &wanted);
        let Wanted { error, mut steps } = wanted;
        if unavailable.is_some() {
            for (_, plan) in &mut steps {
                if matches!(plan, StepPlan::Run { .. }) {
                    *plan = StepPlan::Pass(Some(StepError::Unavailable));
                }
            }
        }
        let keys: Vec<StepKey> = steps.iter().map(|(key, _)| key.clone()).collect();
        let bands: Vec<Band> = bands(&steps, &reads)
            .0
            .into_iter()
            .map(|band| band.on(&voxelized.grid))
            .collect();
        let running: Vec<bool> = steps
            .iter()
            .map(|(_, plan)| matches!(plan, StepPlan::Run { .. }))
            .collect();
        let preview = match shown(&running, pipeline.and_then(|pipeline| pipeline.preview)) {
            Shown::Step(step) => Some(step),
            // Shown without a field of its own.
            Shown::Result | Shown::Mesh => None,
        };
        outputs.running = running.clone();
        // Bands change as the steps are found to read further, and the steps run again.
        let unchanged = status.requested.as_ref() == Some(&keys)
            && outputs.requested_bands == bands
            && preview.is_none_or(|step| outputs.requested_preview == Some(step));
        if unchanged {
            let compiled =
                scripts_compiled(pipeline, &pipelines, &scripts, &sources, &asset_server);
            let room_settled = room.is_none_or(GridRoom::is_settled);
            // A run's brick counts may yet ask for it again with room for more.
            let measured = outputs.measuring.is_empty() && outputs.counting.is_empty();
            settle(
                &mut status,
                pending.is_none() && compiled && room_settled && measured,
            );
            continue;
        }
        settle(&mut status, false);
        // One run at a time, each of what is asked for as it starts: were a run dropped for
        // each change, a value dragged would show nothing until it was let go.
        if pending.is_some() {
            continue;
        }

        let grid = voxelized.grid;
        let passes = plan(&running, preview);
        let mut spare = || outputs.spare.pop().unwrap_or_else(FieldHandle::new);
        let last_output = spare();
        let scratch = passes
            .iter()
            .any(|(_, _, output)| *output == Field::Scratch)
            .then(&mut spare);
        let previewed = preview.map(|_| spare());
        let field = |field: Field| match field {
            Field::Mesh => voxelized.field.clone(),
            Field::Result => last_output.clone(),
            Field::Scratch => scratch.clone().expect("taken for the passes that write it"),
            Field::Preview => previewed.clone().expect("taken for the step previewed"),
        };
        let recipe: Arc<[StepRecipe]> = steps
            .iter()
            .zip(&bands)
            .map(|((_, plan), band)| match plan {
                StepPlan::Pass(_) => None,
                StepPlan::Run { script, values } => Some((script.clone(), values.clone(), *band)),
            })
            .collect();
        // Each pass reads what the one before wrote, the first the voxelized mesh.
        let source_band = voxelized.band.on(&grid);
        let mut input_band = source_band;
        let run_passes: Vec<Pass> = passes
            .iter()
            .map(|&(step, input, output)| {
                let (script, values, band) = recipe[step].clone().expect("only steps that run run");
                let input_band = std::mem::replace(&mut input_band, band);
                Pass {
                    step,
                    script,
                    values,
                    band,
                    input: field(input).id(),
                    input_band,
                    output: field(output),
                }
            })
            .collect();
        let last = passes.last().map(|(step, _, _)| *step);
        let result = match last {
            Some(_) => field(Field::Result),
            None => voxelized.field.clone(),
        };
        let kept_preview = preview.map(|step| (step, field(Field::Preview)));
        let kept: Vec<(usize, FieldHandle)> = last
            .map(|step| (step, result.clone()))
            .into_iter()
            .chain(kept_preview.clone())
            .collect();

        // At first, twice the voxelized mesh's: steps that add surface need more.
        let capacity = outputs
            .capacity
            .unwrap_or_else(|| voxelized.bricks().count().saturating_mul(2))
            .clamp(1, limit.most());
        outputs.asked_capacity = capacity;

        outputs.generation += 1;
        let generation = outputs.generation;
        // From now on the GPU may be writing them.
        for (_, field) in &kept {
            outputs.written.insert(field.id(), generation);
            outputs.unmeasured.insert(field.id());
        }

        status.error = error;
        status.leaked = Vec::new();
        status.steps = steps
            .into_iter()
            .map(|(_, plan)| match plan {
                StepPlan::Pass(error) => error,
                StepPlan::Run { .. } => None,
            })
            .collect();
        debug!(
            ?bands,
            ?reads,
            "Running entity {entity:?}'s steps, each output held at the depths the step after it reads."
        );
        status.requested = Some(keys);
        outputs.requested_bands = bands.clone();
        outputs.requested_preview = preview;
        commands.entity(entity).insert(PendingRun {
            grid,
            check_faces: room.is_some(),
            passes: run_passes,
            recipe,
            result,
            preview: kept_preview,
            kept: kept
                .iter()
                .map(|(step, field)| (*step, field.id()))
                .collect(),
            scratch: scratch.clone(),
            measure: kept.iter().map(|(_, field)| field.id()).collect(),
            source: voxelized.field.clone(),
            source_band,
            generation,
            capacity,
        });
    }
}

/// The depths each step's output holds its values in bricks about, besides its surface, by
/// step, and the voxelized mesh, in model units, given at which depths each step that runs
/// reads its input, in the order they run. From the result back: the result holds only the
/// surface's band, and each field the depths the step after it reads for its own. A step
/// that does not read its input asks nothing of it.
fn bands(steps: &[(StepKey, StepPlan)], reads: &[StepRead]) -> (Vec<MeshBand>, MeshBand) {
    let mut bands = vec![MeshBand::default(); steps.len()];
    let mut held = Depths::NONE;
    let mut reads = reads.iter().rev();
    for ((_, plan), band) in steps.iter().zip(&mut bands).rev() {
        let StepPlan::Run { script, .. } = plan else {
            continue;
        };
        *band = MeshBand(held);
        let read = reads.next();
        held = if script.reads_input() {
            read.unwrap_or(&StepRead::default()).read_for(held)
        } else {
            Depths::NONE
        };
    }
    (bands, MeshBand(held))
}

/// At which depths each step of `wanted` that runs reads its input, as `reads` knows it for
/// these steps; nothing for an entity without them.
fn reads_of(reads: Option<Mut<StepReads>>, wanted: &Wanted) -> Vec<StepRead> {
    reads.map_or_else(Vec::new, |mut reads| {
        reads.set_steps(wanted.fingerprint(), wanted.running());
        reads.reads()
    })
}

/// How many of a run's steps, from the first, read inputs with every brick they asked for,
/// given what each counted: past a step whose output is not whole, the step after reads
/// interpolated values where bricks are missing, and would count them as values its input
/// should hold, though the run with room for them will hold them.
fn read_whole_inputs(counts: &[StepCount]) -> usize {
    counts
        .iter()
        .position(|count| !count.flags.is_whole())
        .map_or(counts.len(), |step| step + 1)
}

/// Voxels by which the voxelized mesh's band may hold more than its first step reads
/// before it is voxelized again to hold less: two cells, so a value dragged back and
/// forth does not voxelize it on every change.
const BAND_SLACK: f32 = 2.0 * distill_core::BRICK as f32;

/// The band a voxelized mesh on `grid` holding `held` should hold for its first step to
/// read `wanted`, if it should change: when it does not hold some of it, or holds depths
/// more than [`BAND_SLACK`] from any of it. Rounded out to whole cells, which bricks are
/// given by.
fn wanted_mesh_band(held: MeshBand, grid: &SdfGrid, wanted: MeshBand) -> Option<MeshBand> {
    let (held_on, wanted_on) = (held.on(grid).depths(), wanted.on(grid).depths());
    // Within a hundredth of a voxel, as a band rounded to cells comes back from voxels.
    if held_on.cover(&wanted_on, 0.01) && wanted_on.cover(&held_on, BAND_SLACK) {
        return None;
    }
    let cell = distill_core::BRICK as f32 * grid.voxel_size;
    let band = MeshBand(wanted.0.map(|low, high| {
        [
            (low / cell + 0.001).floor() * cell,
            (high / cell - 0.001).ceil() * cell,
        ]
    }));
    (band != held).then_some(band)
}

/// What `size_mesh_bands` reads and writes of each entity.
type Banding<'a> = (
    Entity,
    &'a SdfPipeline,
    Option<&'a MeshBand>,
    Option<&'a VoxelizedSdf>,
    Option<&'a mut PipelineStatus>,
    Option<&'a mut StepReads>,
);

/// Sets each mesh's [`MeshBand`] from how far its first step reads it, before the mesh is
/// voxelized, which waits on its [`GridRoom`] until its steps are known; and voxelizes it
/// again when its first step reads further than it holds, or far less far.
fn size_mesh_bands(
    mut commands: Commands,
    pipelines: Res<Assets<Pipeline>>,
    scripts: Res<Scripts>,
    sources: Res<Assets<ScriptSource>>,
    asset_server: Res<AssetServer>,
    mut query: Query<Banding>,
) {
    for (entity, pipeline, band, voxelized, status, step_reads) in query.iter_mut() {
        let Some(wanted) = wanted_steps(
            Some(pipeline),
            &pipelines,
            &scripts,
            &sources,
            &asset_server,
        ) else {
            continue;
        };
        let reads = reads_of(step_reads, &wanted);
        let wanted = bands(&wanted.steps, &reads).1;
        let Some(voxelized) = voxelized else {
            if band != Some(&wanted) {
                commands.entity(entity).insert(wanted);
            }
            continue;
        };
        let Some(band) = wanted_mesh_band(voxelized.band, &voxelized.grid, wanted) else {
            continue;
        };
        debug!(
            "Voxelizing entity {entity:?}'s mesh again to hold depths {:?}, as its first \
             step reads.",
            band.0
        );
        if let Some(mut status) = status {
            settle(&mut status, false);
        }
        let mut entity = commands.entity(entity);
        voxelized.voxelize_again(&mut entity);
        entity.insert(band);
    }
}

/// What `receive_runs` reads and writes of each entity.
type Received<'a> = (
    &'a mut SdfData,
    &'a mut PipelineStatus,
    &'a mut StepOutputs,
    Option<&'a PendingRun>,
    Option<&'a mut GridRoom>,
);

fn receive_runs(mut commands: Commands, done: Res<JobsDone<Run>>, mut query: Query<Received>) {
    for (
        entity,
        RunDone {
            generation,
            kept,
            errors,
            faces,
            steepness,
            count,
            replay,
            fields,
        },
    ) in done.take()
    {
        // The entity may have been despawned meanwhile.
        let Ok((mut sdf, mut status, mut outputs, pending, room)) = query.get_mut(entity) else {
            continue;
        };
        // Only the run asked for last says what the SDF now is; an earlier one that
        // finished first is followed by it.
        let Some(pending) = pending.filter(|pending| pending.generation == generation) else {
            continue;
        };
        if let (Some(probe), Some(mut room)) = (faces, room) {
            probe.start();
            room.probe(probe, pending.grid);
        }
        match steepness {
            Some((probe, fields)) => {
                probe.start();
                outputs.measuring.push((pending.generation, probe, fields));
            }
            // Nothing measures them: trusted as distances, as the measure's absence says.
            None => {
                let ones = vec![1.0; pending.measure.len()];
                outputs.measured(pending.generation, &pending.measure, Some(ones));
            }
        }
        let result = (!pending.passes.is_empty()).then(|| pending.result.clone());
        // Reported as last measured until its own measure is back.
        if let (Some(old), Some(new)) = (&outputs.result, &result)
            && let Some(&steepness) = outputs.steepness.get(&old.id())
            && outputs.unmeasured.contains(&new.id())
        {
            outputs.steepness.insert(new.id(), steepness);
        }
        let old = std::mem::replace(&mut outputs.result, result);
        let old_preview = std::mem::replace(&mut outputs.previewed, pending.preview.clone());
        let replaced = [
            old,
            old_preview.map(|(_, field)| field),
            pending.scratch.clone(),
        ];
        outputs.released.extend(replaced.into_iter().flatten());
        outputs.mesh = Some(pending.source.clone());
        sdf.grid = pending.grid;
        sdf.sdf = pending.result.clone();
        sdf.recipe = pending.recipe.clone();
        sdf.kept = kept;
        sdf.replay = Some(replay);
        // Until the step the preview asks for is kept, it shows what it showed.
        let shown = sdf.preview.id();
        let still = sdf.fields.remove(&shown);
        sdf.fields = fields;
        if let Some(still) = still {
            sdf.fields.entry(shown).or_insert(still);
        }
        count.start();
        outputs.counting.push(Counting {
            generation: pending.generation,
            capacity: pending.capacity,
            counts: count,
            steps: pending
                .passes
                .iter()
                .map(|pass| (pass.step, pass.band))
                .collect(),
        });
        for (step, error) in errors {
            error!("Cannot run step {step} of the pipeline on entity {entity:?}:\n{error}");
            if let Some(slot) = status.steps.get_mut(step) {
                *slot = Some(error.into());
            }
        }
        commands.entity(entity).remove::<PendingRun>();
    }
}

/// What an entity's resolution should become once a run at `current` has needed `bricks`
/// in its mesh and its steps, at most, given the finest its room allows and the most bricks a
/// field may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    Keep,
    /// Coarser, to fit.
    Coarsen(u32),
    /// Back to the finest its room allows, where they now fit.
    Restore,
}

fn fit(current: u32, finest: u32, bricks: u32, most: u32, deep: f32) -> Fit {
    if bricks > most {
        Fit::Coarsen(Coarsened::refit(current, bricks, most, deep))
    } else if current < finest && Coarsened::finest(current, bricks, most, deep) >= finest {
        Fit::Restore
    } else {
        Fit::Keep
    }
}

/// On an entity voxelized back at the resolution set, the steps it was for: it is not
/// restored again for the same steps, should the mesh, sampled finer, not fit after all.
/// It goes once other steps have run, which may have it coarsened anew.
#[derive(Component)]
struct Restored(Vec<StepKey>);

/// What `read_counts` reads and writes of each entity.
type Counted<'a> = (
    Entity,
    &'a mut StepOutputs,
    &'a mut PipelineStatus,
    &'a VoxelizedSdf,
    Option<&'a Coarsened>,
    Option<&'a Restored>,
    Option<&'a mut StepReads>,
);

/// Reads back what each run's steps asked for and found. The resolution follows what the
/// latest run needs, its mesh's bricks and its steps': coarser when they pass the brick
/// limit, and back to the resolution set when they fit there, once for the same steps. At
/// the same resolution, a run that needed more than the pools now hold runs again with
/// room. A step whose surface still reached past its bricks after its rounds is reported.
fn read_counts(mut commands: Commands, limit: BrickLimit, mut query: Query<Counted>) {
    let Some(device) = limit.device() else {
        return;
    };
    let device = device.wgpu_device();
    let most = limit.most();
    for (entity, mut outputs, mut status, voxelized, coarsened, restored, mut step_reads) in
        query.iter_mut()
    {
        let latest = outputs.generation;
        let mut overflowed = None;
        let mut found = None;
        outputs.counting.retain(
            |Counting {
                 generation,
                 capacity,
                 counts,
                 steps,
             }| {
                let Some(counted) = counts.poll(device) else {
                    return true;
                };
                match counted {
                    Ok(counts) => {
                        let bricks = counts.iter().map(|count| count.bricks).max();
                        if let Some(bricks) = bricks.filter(|bricks| bricks > capacity) {
                            overflowed = overflowed.max(Some(bricks));
                        }
                        // An older run's steps are not the ones asked for now.
                        if *generation == latest {
                            found = Some((counts, steps.clone()));
                        }
                    }
                    Err(error) => error!(
                        "Cannot read back how many bricks entity {entity:?}'s steps took: {error}"
                    ),
                }
                false
            },
        );
        if let Some((counts, counted)) = &found {
            let mut leaked = vec![false; status.steps.len()];
            for (&(step, _), count) in counted.iter().zip(counts) {
                if let Some(slot) = leaked.get_mut(step) {
                    *slot = count.flags.leaked();
                }
            }
            if status.leaked != leaked {
                status.leaked = leaked;
            }
            // Steps that read values their input did not hold, where those mattered: their
            // inputs hold more, and `queue_runs` runs them again with the bands that gives.
            if let (Some(reads), Some(keys)) = (step_reads.as_mut(), &status.requested) {
                let steps = fingerprint(keys);
                let trusted = counted.iter().zip(counts).take(read_whole_inputs(counts));
                for (running, (&(step, _), count)) in trusted.enumerate() {
                    if reads.take_run(steps, running, count.unheld, &voxelized.grid) {
                        debug!(
                            "Step {step} of entity {entity:?} read {:?} past its input; \
                             running it again with its input holding that.",
                            count.unheld
                        );
                    }
                }
            }
        }
        let needed = found
            .as_ref()
            .map(|(counts, _)| counts.iter().map(|count| count.bricks).max().unwrap_or(0));
        let current = voxelized.resolution();
        let deep = voxelized.band.deep_cells(&voxelized.grid);
        let resolution = needed.map_or(Fit::Keep, |steps| {
            fit(
                current,
                voxelized.finest(),
                steps.max(voxelized.bricks().count()),
                most,
                deep,
            )
        });
        let keys = status.requested.clone();
        // Restored once for the same steps, and only from a resolution coarsened to fit.
        let restorable = coarsened.is_some()
            && keys.is_some()
            && restored.is_none_or(|restored| Some(&restored.0) != keys.as_ref());
        if found.is_some() && restored.is_some_and(|restored| Some(&restored.0) != keys.as_ref()) {
            commands.entity(entity).remove::<Restored>();
        }
        let resolution = match resolution {
            Fit::Restore if !restorable => Fit::Keep,
            fit => fit,
        };
        // Voxelized again: not settled until its steps have run on the new grid, which
        // `queue_runs` sees only once the mesh is voxelized.
        if resolution != Fit::Keep {
            settle(&mut status, false);
        }
        match resolution {
            Fit::Coarsen(resolution) => {
                let bricks = needed.unwrap_or_default().max(voxelized.bricks().count());
                warn!(
                    bricks,
                    most,
                    "Entity {entity:?}'s steps take {bricks} bricks at resolution {current}, \
                     more than the {most} allowed; voxelizing it at {resolution} instead."
                );
                commands
                    .entity(entity)
                    .remove::<VoxelizedSdf>()
                    .insert(Coarsened {
                        resolution,
                        bricks,
                        most,
                    });
                continue;
            }
            Fit::Restore => {
                info!(
                    "Entity {entity:?}'s steps now fit at resolution {}; voxelizing it there \
                     again.",
                    voxelized.finest()
                );
                commands
                    .entity(entity)
                    .remove::<(VoxelizedSdf, Coarsened)>()
                    .insert(Restored(keys.expect("checked above")));
                continue;
            }
            Fit::Keep => {}
        }
        // Past what the pools now hold: a later run may already have asked for more.
        if let Some(bricks) = overflowed.filter(|&bricks| bricks > outputs.asked_capacity) {
            // A little more than asked for, so a value dragged a little further fits too.
            let capacity = bricks.saturating_add(bricks / 4).min(most);
            info!(
                "Entity {entity:?}'s steps took {bricks} bricks; running them again with room \
                 for {capacity}."
            );
            outputs.capacity = Some(outputs.capacity.unwrap_or(0).max(capacity));
            // Asked for again, as if its steps had changed.
            status.requested = None;
            continue;
        }
        let leaked = found
            .iter()
            .flat_map(|(counts, _)| counts)
            .filter(|count| count.flags.leaked())
            .count();
        if leaked > 0 {
            warn!(
                "{leaked} of entity {entity:?}'s steps still reach past their bricks after \
                 giving them more; the preview marches them carefully, and their surface may \
                 have holes where it is finer than a cell."
            );
        }
    }
}

/// Reads back each measure of how steep a run's fields are that has arrived. A field whose
/// measure cannot be read stays marched as carefully as any field is.
fn read_steepness(device: Option<Res<RenderDevice>>, mut query: Query<(Entity, &mut StepOutputs)>) {
    let Some(device) = device else {
        return;
    };
    for (entity, mut outputs) in query.iter_mut() {
        if outputs.measuring.is_empty() {
            continue;
        }
        let mut arrived = Vec::new();
        outputs.measuring.retain(|(generation, probe, fields)| {
            match probe.poll(device.wgpu_device()) {
                None => return true,
                Some(Ok(found)) => arrived.push((*generation, fields.clone(), Some(found))),
                Some(Err(error)) => {
                    error!("Cannot measure how steep entity {entity:?}'s fields are: {error}");
                    arrived.push((*generation, fields.clone(), None));
                }
            }
            false
        });
        for (generation, fields, found) in arrived {
            outputs.measured(generation, &fields, found);
        }
    }
}

/// Points the preview at the chosen step's output, once a run has kept it, and says how
/// steep it and the result are. A field a run has been asked to write since it was last
/// measured is marched as carefully as any field is, and reported as last measured, or as
/// a distance before its first measure.
fn update_preview(mut query: Query<(&mut SdfData, &StepOutputs, Option<&SdfPipeline>)>) {
    for (mut sdf, outputs, pipeline) in query.iter_mut() {
        let asked = pipeline.and_then(|pipeline| pipeline.preview);
        let preview = match shown(&outputs.running, asked) {
            Shown::Result => sdf.sdf.clone(),
            Shown::Mesh => outputs.mesh.clone().unwrap_or_else(|| sdf.preview.clone()),
            Shown::Step(step) => match &outputs.previewed {
                Some((kept, field)) if *kept == step => field.clone(),
                // Until a run keeps it, the preview shows what it showed.
                _ => sdf.preview.clone(),
            },
        };
        // Not measured: the voxelized mesh, which is a true distance, or not back yet.
        let measured = |field: &FieldHandle| *outputs.steepness.get(&field.id()).unwrap_or(&1.0);
        let result = measured(&sdf.sdf);
        let previewed = if outputs.unmeasured.contains(&preview.id()) {
            MAX_MARCH_STEEPNESS
        } else {
            measured(&preview)
        };
        if sdf.preview != preview {
            sdf.preview = preview;
        }
        if sdf.steepness != result || sdf.preview_steepness != previewed {
            sdf.steepness = result;
            sdf.preview_steepness = previewed;
        }
    }
}

/// Makes the fields runs replaced spare once nothing shows them, for the next run to write,
/// and lets go of the spare ones once settled: so a value dragged writes the same few
/// fields over, and a pipeline left alone holds only what it shows.
fn release_fields(mut query: Query<(&mut SdfData, &mut StepOutputs, &PipelineStatus)>) {
    for (mut sdf, mut outputs, status) in query.iter_mut() {
        if !outputs.released.is_empty() {
            let shown = [sdf.sdf.id(), sdf.preview.id()];
            let outputs = &mut *outputs;
            let free = |field: &mut FieldHandle| !shown.contains(&field.id());
            let freed: Vec<_> = outputs.released.extract_if(.., free).collect();
            for field in &freed {
                if sdf.fields.contains_key(&field.id()) {
                    sdf.fields.remove(&field.id());
                }
            }
            outputs.spare.extend(freed);
        }
        if status.is_settled() && !outputs.spare.is_empty() {
            let StepOutputs {
                spare,
                steepness,
                unmeasured,
                written,
                ..
            } = &mut *outputs;
            for field in spare.drain(..) {
                steepness.remove(&field.id());
                unmeasured.remove(&field.id());
                written.remove(&field.id());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use distill_gpu::FieldFlags;

    fn run(source: &str, values: &[(&str, f64)]) -> (StepKey, StepPlan) {
        let script = Script::compile(source).unwrap_or_else(|e| panic!("{e}"));
        let values = values.iter().map(|(n, v)| (n.to_string(), *v)).collect();
        let plan = StepPlan::Run {
            script: Arc::new(script),
            values,
        };
        (StepKey::Pass, plan)
    }

    fn grid() -> SdfGrid {
        SdfGrid {
            min: bevy::math::Vec3::ZERO,
            voxel_size: 0.1,
            resolution: bevy::math::UVec3::splat(100),
        }
    }

    const SHELL: &str = "override thickness: f32 = 1.0;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - thickness); }";
    const OFFSET: &str = "override amount: f32 = 0.5;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }";
    const SHAPE: &str = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - 1.0; }";

    fn at(low: f32, high: f32) -> Depths {
        Depths::range(low, high)
    }

    /// A step that reads its input at `depths` as well as its surface's.
    fn reading(depths: Depths) -> StepRead {
        let mut reads = StepReads::default();
        reads.set_steps(1, 1);
        // On a grid so fine that the voxels about them are nothing.
        let fine = SdfGrid {
            voxel_size: 1e-6,
            ..grid()
        };
        assert!(reads.take_run(1, 0, depths, &fine));
        reads.reads().remove(0)
    }

    /// Readings count up to and including the first step that ran out of bricks, whose
    /// own input was whole, and not from the steps after, whose inputs were not.
    #[test]
    fn readings_count_only_from_steps_whose_inputs_were_whole() {
        let count = |flags| StepCount {
            flags: FieldFlags(flags),
            ..default()
        };
        let whole = count(0);
        let overflowed = count(FieldFlags::OVERFLOWED | FieldFlags::NOT_WHOLE);
        let after = count(FieldFlags::NOT_WHOLE);
        assert_eq!(read_whole_inputs(&[whole.clone(), whole.clone()]), 2);
        assert_eq!(
            read_whole_inputs(&[
                whole.clone(),
                overflowed.clone(),
                after.clone(),
                after.clone()
            ]),
            2
        );
        assert_eq!(read_whole_inputs(&[overflowed.clone(), after.clone()]), 1);
        assert_eq!(read_whole_inputs(&[]), 0);
    }

    /// Each field holds the depths the step after it reads, back to the mesh; a step that
    /// makes a shape of its own asks nothing of the field before it, and a step switched off
    /// passes on what the step after asks.
    #[test]
    fn each_field_holds_the_depths_the_step_after_reads() {
        let near = |held: MeshBand, wanted: Depths| {
            assert!(
                held.0.cover(&wanted, 1e-4) && wanted.cover(&held.0, 1e-4),
                "{held:?}, not {wanted:?}"
            );
        };
        let surface = at(0.0, 0.0);
        let none = MeshBand::default();
        let deep = reading(at(-1.0, -1.0));
        let (fields, mesh) = bands(
            &[run(SHAPE, &[]), run(SHELL, &[])],
            &[StepRead::default(), deep.clone()],
        );
        near(fields[0], surface.and(at(-1.0, -1.0)));
        assert_eq!((fields[1], mesh), (none, none));

        // Both what the first step reads and what the last does through it, and nothing
        // between.
        let off = (StepKey::Pass, StepPlan::Pass(None));
        let (fields, mesh) = bands(
            &[run(OFFSET, &[]), off, run(SHELL, &[])],
            &[reading(at(3.0, 3.0)), deep],
        );
        near(fields[0], surface.and(at(-1.0, -1.0)));
        assert_eq!(fields[1..], [none, none]);
        near(mesh, surface.and(at(-1.0, -1.0)).and(at(3.0, 3.0)));

        // On a grid of 0.1 a voxel, 3 voxels about each.
        let on = mesh.on(&grid()).depths();
        assert!(on.cover(&at(27.0, 33.0), 0.01) && on.cover(&at(-3.0, 3.0), 0.01));
        assert!(!on.cover(&at(20.0, 20.0), 0.01), "{on:?}");
    }

    /// The mesh is voxelized again for depths it does not hold, rounded out to whole cells,
    /// and when it holds some more than two cells from any wanted, not a little less.
    #[test]
    fn the_meshs_band_grows_at_once_and_shrinks_with_slack() {
        let grid = grid();
        let none = MeshBand::default();
        let near = |a: MeshBand, b: Depths| a.0.cover(&b, 1e-4) && b.cover(&a.0, 1e-4);
        assert_eq!(wanted_mesh_band(none, &grid, none), None);
        // A voxel in, at 0.1 a voxel: a cell.
        let grown = wanted_mesh_band(none, &grid, MeshBand(at(-0.1, 0.0))).unwrap();
        assert!(near(grown, at(-0.8, 0.0)), "{grown:?}");
        assert_eq!(
            wanted_mesh_band(grown, &grid, MeshBand(at(-0.8, 0.0))),
            None
        );
        // Two cells shallower is within the slack.
        assert_eq!(wanted_mesh_band(grown, &grid, none), None);
        let deeper = wanted_mesh_band(grown, &grid, MeshBand(at(-2.0, 0.0))).unwrap();
        assert!(near(deeper, at(-2.4, 0.0)), "{deeper:?}");
        assert_eq!(wanted_mesh_band(deeper, &grid, none), Some(none));

        // Depths alone, short of which it holds nothing.
        let held = wanted_mesh_band(none, &grid, MeshBand(at(4.1, 4.2))).unwrap();
        assert!(near(held, at(4.0, 4.8)), "{held:?}");
        assert_eq!(wanted_mesh_band(held, &grid, MeshBand(at(4.6, 4.7))), None);
        assert!(wanted_mesh_band(held, &grid, MeshBand(at(3.5, 4.2))).is_some());
        assert!(wanted_mesh_band(held, &grid, MeshBand(at(6.5, 6.6))).is_some());
    }

    /// The resolution follows the bricks a run needs: coarser past the limit, back to the
    /// one set once they fit there with room to spare, and otherwise kept, so a little
    /// more or less does not voxelize the mesh again.
    #[test]
    fn the_resolution_follows_the_bricks_a_run_needs() {
        assert_eq!(fit(512, 512, 400_000, 100_000, 0.0), Fit::Coarsen(243));
        assert_eq!(fit(512, 512, 90_000, 100_000, 0.0), Fit::Keep);
        // As fine as its room allows, there is nothing to restore.
        assert_eq!(fit(204, 204, 10, 100_000, 0.0), Fit::Keep);
        // Coarsened from there, it is restored though its bricks would not fit at 512.
        assert_eq!(fit(150, 204, 40_000, 100_000, 0.0), Fit::Restore);
        // At 256, a quarter of the bricks they would take at 512.
        assert_eq!(fit(256, 512, 20_000, 100_000, 0.0), Fit::Restore);
        assert_eq!(fit(256, 512, 24_000, 100_000, 0.0), Fit::Keep);
        assert_eq!(fit(256, 512, 90_000, 100_000, 0.0), Fit::Keep);
    }

    /// A field's name, kept by nothing.
    fn field() -> FieldId {
        FieldHandle::new().id()
    }

    /// `outputs` once run `generation` has been asked to write `fields`, as `queue_runs`
    /// leaves them.
    fn ask_to_write(outputs: &mut StepOutputs, generation: u64, fields: &[FieldId]) {
        for &field in fields {
            outputs.written.insert(field, generation);
            outputs.unmeasured.insert(field);
        }
    }

    #[test]
    fn a_field_asked_to_be_written_again_waits_for_its_own_measure() {
        let (a, b) = (field(), field());
        let mut outputs = StepOutputs::default();
        ask_to_write(&mut outputs, 1, &[a, b]);
        outputs.measured(1, &[a, b], Some(vec![1.0, 2.0]));
        assert_eq!(outputs.steepness, HashMap::from([(a, 1.0), (b, 2.0)]));
        assert!(outputs.unmeasured.is_empty());

        // Run 2 rewrites `a` only. Until its measure is back, `a` is unmeasured but keeps
        // its last measure for the status; `b` is untouched.
        ask_to_write(&mut outputs, 2, &[a]);
        assert_eq!(outputs.unmeasured, HashSet::from([a]));
        assert_eq!(outputs.steepness[&a], 1.0);

        // A measure from run 1 arriving late says nothing of what run 2 wrote.
        outputs.measured(1, &[a], Some(vec![5.0]));
        assert_eq!(outputs.unmeasured, HashSet::from([a]));
        assert_eq!(outputs.steepness[&a], 1.0);

        outputs.measured(2, &[a], Some(vec![4.0]));
        assert!(outputs.unmeasured.is_empty());
        assert_eq!(outputs.steepness, HashMap::from([(a, 4.0), (b, 2.0)]));
    }

    #[test]
    fn measures_count_whatever_order_they_arrive_in() {
        let a = field();
        let mut outputs = StepOutputs::default();
        ask_to_write(&mut outputs, 1, &[a]);
        ask_to_write(&mut outputs, 2, &[a]);
        outputs.measured(2, &[a], Some(vec![3.0]));
        outputs.measured(1, &[a], Some(vec![8.0]));
        assert_eq!(outputs.steepness[&a], 3.0);
        assert!(outputs.unmeasured.is_empty());
    }

    #[test]
    fn a_measure_that_fails_leaves_the_field_unmeasured_and_its_last_measure_reported() {
        let a = field();
        let mut outputs = StepOutputs::default();
        ask_to_write(&mut outputs, 1, &[a]);
        outputs.measured(1, &[a], Some(vec![2.0]));
        ask_to_write(&mut outputs, 2, &[a]);
        outputs.measured(2, &[a], None);
        assert_eq!(outputs.unmeasured, HashSet::from([a]));
        assert_eq!(outputs.steepness[&a], 2.0);
    }

    #[test]
    fn settling_as_before_leaves_the_status_unchanged() {
        let mut world = World::new();
        let entity = world.spawn(PipelineStatus::default()).id();
        let settle_it = world.register_system(|mut statuses: Query<&mut PipelineStatus>| {
            settle(&mut statuses.single_mut().unwrap(), true);
        });
        // Whether the status changed since this last ran.
        let changed = world
            .register_system(|statuses: Query<(), Changed<PipelineStatus>>| !statuses.is_empty());
        world.run_system(settle_it).unwrap();
        assert!(world.run_system(changed).unwrap());
        // Settled again, as every frame asks, it is not changed.
        world.run_system(settle_it).unwrap();
        assert!(!world.run_system(changed).unwrap());
        assert!(world.get::<PipelineStatus>(entity).unwrap().is_settled());
    }

    use Field::{Mesh, Preview, Result, Scratch};

    #[test]
    fn steps_write_the_result_and_scratch_in_turn_ending_in_the_result() {
        assert_eq!(plan(&[], None), []);
        assert_eq!(plan(&[true], None), [(0, Mesh, Result)]);
        assert_eq!(
            plan(&[true; 3], None),
            [
                (0, Mesh, Result),
                (1, Result, Scratch),
                (2, Scratch, Result)
            ]
        );
        // Steps that pass their input through have no pass.
        assert_eq!(
            plan(&[true, false, true, false], None),
            [(0, Mesh, Scratch), (2, Scratch, Result)]
        );
    }

    #[test]
    fn the_previewed_step_writes_its_own_field() {
        assert_eq!(
            plan(&[true; 4], Some(1)),
            [
                (0, Mesh, Result),
                (1, Result, Preview),
                (2, Preview, Scratch),
                (3, Scratch, Result),
            ]
        );
        assert_eq!(
            plan(&[true; 2], Some(0)),
            [(0, Mesh, Preview), (1, Preview, Result)]
        );
    }

    #[test]
    fn the_preview_shows_the_last_step_up_to_it_that_runs() {
        let running = [false, true, false, true];
        assert_eq!(shown(&running, None), Shown::Result);
        assert_eq!(shown(&running, Some(0)), Shown::Mesh);
        assert_eq!(shown(&running, Some(2)), Shown::Step(1));
        // The last step that runs is the result's.
        assert_eq!(shown(&running, Some(3)), Shown::Result);
        // A step there is not.
        assert_eq!(shown(&running, Some(9)), Shown::Result);
    }
}

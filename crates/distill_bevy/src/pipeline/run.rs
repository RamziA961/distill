//! Runs each entity's pipeline in the render world, from its voxelized mesh to its SDF.
//!
//! Every run computes every step from the voxelized mesh: steps are cheap beside
//! voxelizing, and a run that starts from nothing it did not make cannot be thrown off by
//! another, dropped or still on its way. A run keeps only the result, and the output the
//! preview shows when that is another step's: its steps write the result and one scratch
//! field in turn, so a pipeline holds two or three fields however many steps it has. Other
//! steps' outputs are computed again when read ([`crate::SdfData::read_back_at`]). A step
//! switched off passes its input through without a pass of its own. The mesh is voxelized
//! again only when its grid changes, as the room its steps need does.
//!
//! Fields are sparse ([`crate::sdf::SparseFields`]), each standing for an image: the result
//! and the previewed output are also written out dense into theirs, for the preview and
//! for reading back; the scratch field's image is a placeholder. Each step's output has a
//! pool of bricks the main world sizes, at first from the voxelized mesh's: a run whose
//! steps need more is run again with room for them, once their counts come back, and a
//! mesh whose steps need more than the brick budget is voxelized coarser. After each run, a
//! check of the result's faces says whether the result reaches the grid's edge.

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
        render_asset::RenderAssets,
        render_resource::{Texture, TextureUsages},
        renderer::RenderDevice,
        texture::GpuImage,
    },
};
use distill_core::SdfGrid;
use distill_gpu::{
    BrickCount, BrickTally, FaceCheck, FaceProbe, Script, ScriptError, SparseSdf, SteepnessCheck,
    SteepnessProbe,
};

use super::{Pipeline, SdfPipeline};
use crate::{
    Coarsened, GridRoom, MAX_MARCH_STEEPNESS, ScriptSource, ScriptSystems, Scripts,
    VoxelResolution, VoxelizationSystems, VoxelizedSdf,
    render_jobs::{Encoder, JobsDone, RenderJob, add_render_jobs},
    sdf::{GpuSteps, Replay, SdfData, SharedSteps, SparseFields, StepRecipe, sdf_image},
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
}

/// How an entity's pipeline went.
#[derive(Component, Debug, Default)]
pub struct PipelineStatus {
    /// The keys of the run last asked for, one per step.
    requested: Option<Vec<StepKey>>,
    /// Why the pipeline itself could not run, if it could not.
    error: Option<StepError>,
    /// Why each step could not run, by step.
    steps: Vec<Option<StepError>>,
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
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        for (key, _) in &self.steps {
            key.hash(&mut hasher);
        }
        hasher.finish()
    }

    /// How far the steps that run say they reach, together, in model units: each reads
    /// what the one before left, so their reaches add up.
    pub(super) fn reach(&self) -> f64 {
        self.steps
            .iter()
            .filter_map(|(_, plan)| match plan {
                StepPlan::Pass(_) => None,
                StepPlan::Run { script, values } => {
                    let values: Vec<_> = values.iter().map(|(n, v)| (n.as_str(), *v)).collect();
                    // A reach that cannot be worked out is refused when the script compiles.
                    script.reach(&values)?.ok()
                }
            })
            .sum()
    }
}

/// What a step does, and why not if it passes its input through.
enum StepPlan {
    Pass(Option<StepError>),
    Run {
        script: Arc<Script>,
        values: Vec<(String, f64)>,
    },
}

/// An image a run reads or writes.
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
    result: Option<Handle<Image>>,
    scratch: Option<Handle<Image>>,
    /// The field holding the output the preview shows, with its step: a new one for each
    /// step shown, so a field never holds two steps' outputs.
    preview: Option<(usize, Handle<Image>)>,
    /// Which steps run, as last asked for.
    running: Vec<bool>,
    /// The step whose output the last run asked for kept for the preview.
    requested_preview: Option<usize>,
    /// The step whose output the preview field holds after the last run heard of, and
    /// the field.
    previewed: Option<(usize, Handle<Image>)>,
    /// The voxelized mesh the last run heard of started from, on the SDF's grid: the mesh
    /// being voxelized again may be half written, or on another grid.
    mesh: Option<Handle<Image>>,
    /// How steep each image a step wrote is, as last measured, which the status reports.
    /// The voxelized mesh is a true distance, so it is not measured.
    steepness: HashMap<AssetId<Image>, f32>,
    /// The images a run has been asked to write since they were last measured, whose
    /// measure says nothing of what they now hold. The preview marches them as carefully
    /// as any field until a measure of what they hold comes back.
    unmeasured: HashSet<AssetId<Image>>,
    /// Counts the runs asked for, so a measure can be told from one of an older run.
    generation: u64,
    /// The run that last wrote each image, by its generation.
    written: HashMap<AssetId<Image>, u64>,
    /// Measures of how steep the images runs wrote are, on their way back from the GPU,
    /// each with its run's generation and the images in the order it measures them.
    measuring: Vec<(u64, SteepnessProbe, Vec<AssetId<Image>>)>,
    /// The bricks a step's output may hold, once a run has needed more than the first
    /// guess.
    capacity: Option<u32>,
    /// The most bricks any step of a run asked for, on its way back from the GPU, with the
    /// run's generation and capacity.
    counting: Vec<(u64, u32, BrickCount)>,
}

impl StepOutputs {
    /// Takes how steep `images`, written by run `generation`, are: `None` where they could
    /// not be measured. Only a measure of what an image holds now counts.
    fn measured(&mut self, generation: u64, images: &[AssetId<Image>], found: Option<Vec<f32>>) {
        for (index, image) in images.iter().enumerate() {
            if self.written.get(image) != Some(&generation) {
                continue;
            }
            // Not measured: left marched as carefully as any field, and reported as last
            // measured.
            if let Some(&steepness) = found.as_ref().and_then(|found| found.get(index)) {
                self.steepness.insert(*image, steepness);
                self.unmeasured.remove(image);
            }
        }
    }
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
    result: Handle<Image>,
    /// The step whose output it keeps for the preview, and the field.
    preview: Option<(usize, Handle<Image>)>,
    /// The fields it keeps, by the step whose output each holds, for reading back.
    kept: Vec<(usize, AssetId<Image>)>,
    /// The fields it keeps, to measure how steep they are.
    measure: Vec<AssetId<Image>>,
    /// The voxelized mesh the pipeline starts from.
    source: Handle<Image>,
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
    input: AssetId<Image>,
    output: AssetId<Image>,
}

/// Running an entity's [`PendingRun`]: its passes, in order, into one encoder.
struct Run;

/// What the main world hears once a run is submitted.
struct RunDone {
    /// Which run it was, as [`StepOutputs::generation`] counts them.
    generation: u64,
    texture: Texture,
    /// The voxelized mesh's texture.
    source: Texture,
    /// The fields it kept, by the step whose output each holds.
    kept: Vec<(usize, Texture)>,
    /// Steps the GPU refused, which passed their input through instead.
    errors: Vec<(usize, ScriptError)>,
    /// The check of the result's faces, if one was asked for, to read back once submitted.
    faces: Option<FaceProbe>,
    /// How steep each image the run wrote is, to read back once submitted, with the images.
    steepness: Option<(SteepnessProbe, Vec<AssetId<Image>>)>,
    /// The most bricks any step's output asked for, none without steps, to read back once
    /// submitted.
    count: BrickCount,
    /// How it computed its steps' outputs, to compute again those it did not keep.
    replay: Replay,
    /// The sparse field each image it read or wrote stands for.
    fields: HashMap<AssetId<Image>, Arc<SparseSdf>>,
}

struct RunJob {
    generation: u64,
    passes: Vec<Pass>,
    grid: SdfGrid,
    check_faces: bool,
    result: AssetId<Image>,
    source: AssetId<Image>,
    kept: Vec<(usize, AssetId<Image>)>,
    measure: Vec<AssetId<Image>>,
    capacity: u32,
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
        SRes<RenderAssets<GpuImage>>,
        Option<SRes<GpuFaceCheck>>,
        Option<SRes<GpuSteepnessCheck>>,
        SResMut<SparseFields>,
        Option<SRes<SharedSteps>>,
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
            kept: run.kept.clone(),
            measure: run.measure.clone(),
            capacity: run.capacity,
        }
    }

    fn record(
        job: &mut RunJob,
        (images, face_check, steepness_check, fields, steps): &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<RunDone> {
        let steps = steps.as_ref()?.0.clone();
        let texture = |id: AssetId<Image>| Some(images.get(id)?.texture.clone());
        let kept = job
            .kept
            .iter()
            .map(|(step, id)| Some((*step, texture(*id)?)))
            .collect::<Option<Vec<_>>>()?;
        let result = images.get(job.result)?;
        let source = texture(job.source)?;
        // Not before the voxelizer has given the mesh's field.
        let source_field = fields.0.get(&job.source)?.clone();
        let capacity = job.capacity;
        // Not before every field a pass writes has an image to stand for it.
        for pass in &job.passes {
            images.get(pass.output)?;
        }
        let mut errors = Vec::new();
        let mut tally = BrickTally::new(device.wgpu_device(), job.passes.len() as u32);
        for pass in &job.passes {
            let input = fields.0.get(&pass.input)?.clone();
            // Exactly as large as the run says, so a step computed again gives the bricks it
            // did here.
            let output = fields
                .0
                .get(&pass.output)
                .filter(|field| *field.grid() == job.grid && field.capacity() == capacity);
            let output = match output {
                Some(output) => output.clone(),
                None => {
                    let field = SparseSdf::new(device.wgpu_device(), &job.grid, capacity)
                        .expect("capacities are kept within what the GPU holds");
                    let field = Arc::new(field);
                    fields.0.insert(pass.output, field.clone());
                    field
                }
            };
            if let Err(error) = steps.run(
                device,
                encoder.get(),
                &pass.script,
                &pass.values,
                &input,
                &output,
                Some(&mut tally),
            ) {
                // Checked before it got here, so this is the GPU refusing the script.
                errors.push((pass.step, error));
            }
        }
        // The fields the preview draws and runs read back, written out dense. Without
        // steps, the result is the voxelized mesh, which is already.
        for &(_, id) in &job.kept {
            if id == job.source {
                continue;
            }
            let field = fields.0.get(&id).expect("written by a pass");
            let image = images.get(id).expect("found above");
            steps.densifier().record(
                device.wgpu_device(),
                encoder.get(),
                field,
                &image.texture_view,
                0..u32::MAX,
                None,
            );
        }
        let faces = face_check
            .as_ref()
            .filter(|_| job.check_faces)
            .map(|check| {
                check.0.record(
                    device.wgpu_device(),
                    encoder.get(),
                    &job.grid,
                    &result.texture_view,
                )
            });
        let steepness = steepness_check.as_ref().and_then(|check| {
            let views: Vec<_> = job
                .measure
                .iter()
                .map(|id| Some(&images.get(*id)?.texture_view))
                .collect::<Option<_>>()?;
            let probe = check.0.record(
                device.wgpu_device(),
                encoder.get(),
                &job.grid,
                &views.iter().map(|view| &***view).collect::<Vec<_>>(),
            )?;
            Some((probe, job.measure.clone()))
        });
        Some(RunDone {
            generation: job.generation,
            faces,
            steepness,
            texture: result.texture.clone(),
            source,
            kept,
            errors,
            count: tally.finish(),
            fields: std::iter::once(job.source)
                .chain(job.passes.iter().map(|pass| pass.output))
                .filter_map(|id| Some((id, fields.0.get(&id)?.clone())))
                .collect(),
            replay: Replay {
                source: source_field,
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
            (
                add_sdf,
                queue_runs,
                receive_runs,
                read_steepness,
                read_counts,
                update_preview,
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
            forget_fields
                .after(RenderSystems::PrepareAssets)
                .before(RenderSystems::Render),
        );
        match GpuSteps::new(&device) {
            Ok(steps) => {
                render_app.insert_resource(SharedSteps(Arc::new(steps)));
            }
            Err(error) => {
                error!("Cannot build what runs steps; no pipeline will run: {error}");
            }
        }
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
    }
}

/// Forgets the sparse fields whose images are gone, as a new grid or a step previewed in
/// place of another leaves them.
fn forget_fields(mut fields: ResMut<SparseFields>, images: Res<RenderAssets<GpuImage>>) {
    fields.0.retain(|id, _| images.get(*id).is_some());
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
                sdf: voxelized.image.clone(),
                preview: voxelized.image.clone(),
                steepness: 1.0,
                preview_steepness: 1.0,
                texture: None,
                source_texture: None,
                replay: None,
                fields: HashMap::new(),
                recipe: Arc::new([]),
                kept: Vec::new(),
            },
            PipelineStatus::default(),
            StepOutputs::default(),
        ));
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
);

#[allow(clippy::too_many_arguments)]
fn queue_runs(
    mut commands: Commands,
    pipelines: Res<Assets<Pipeline>>,
    scripts: Res<Scripts>,
    sources: Res<Assets<ScriptSource>>,
    asset_server: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    limit: BrickLimit,
    mut query: Query<RunState>,
) {
    for (entity, voxelized, mut status, mut outputs, pipeline, pending, room) in query.iter_mut() {
        if !voxelized.is_voxelized() {
            settle(&mut status, false);
            continue;
        }
        // A new grid: every step runs again, into fields of its size.
        if outputs.grid != Some(voxelized.grid) {
            let generation = outputs.generation;
            *outputs = StepOutputs {
                grid: Some(voxelized.grid),
                generation,
                ..default()
            };
            status.requested = None;
        }
        let Some(Wanted { error, steps }) =
            wanted_steps(pipeline, &pipelines, &scripts, &sources, &asset_server)
        else {
            settle(&mut status, false);
            continue;
        };
        let keys: Vec<StepKey> = steps.iter().map(|(key, _)| key.clone()).collect();
        let running: Vec<bool> = steps
            .iter()
            .map(|(_, plan)| matches!(plan, StepPlan::Run { .. }))
            .collect();
        let preview = match shown(&running, pipeline.and_then(|pipeline| pipeline.preview)) {
            Shown::Step(step) => Some(step),
            Shown::Result | Shown::Mesh => {
                // Shown without a field of its own.
                outputs.preview = None;
                None
            }
        };
        outputs.running = running.clone();
        let unchanged = status.requested.as_ref() == Some(&keys)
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

        let grid = voxelized.grid;
        let new_field =
            |images: &mut Assets<Image>| images.add(sdf_image(&grid, TextureUsages::COPY_DST));
        let passes = plan(&running, preview);
        if outputs.result.is_none() {
            outputs.result = Some(new_field(&mut images));
        }
        if passes
            .iter()
            .any(|(_, _, output)| *output == Field::Scratch)
            && outputs.scratch.is_none()
        {
            // Only stands for the sparse field, which is never written out dense.
            let placeholder = SdfGrid {
                resolution: UVec3::ONE,
                ..grid
            };
            outputs.scratch = Some(images.add(sdf_image(&placeholder, TextureUsages::empty())));
        }
        if let Some(step) = preview
            && outputs
                .preview
                .as_ref()
                .is_none_or(|(held, _)| *held != step)
        {
            outputs.preview = Some((step, new_field(&mut images)));
        }
        let field = |field: Field| match field {
            Field::Mesh => voxelized.image.clone(),
            Field::Result => outputs.result.clone().expect("made above"),
            Field::Scratch => outputs.scratch.clone().expect("made above"),
            Field::Preview => outputs.preview.as_ref().expect("made above").1.clone(),
        };
        let recipe: Arc<[StepRecipe]> = steps
            .iter()
            .map(|(_, plan)| match plan {
                StepPlan::Pass(_) => None,
                StepPlan::Run { script, values } => Some((script.clone(), values.clone())),
            })
            .collect();
        let run_passes: Vec<Pass> = passes
            .iter()
            .map(|&(step, input, output)| {
                let (script, values) = recipe[step].clone().expect("only steps that run run");
                Pass {
                    step,
                    script,
                    values,
                    input: field(input).id(),
                    output: field(output).id(),
                }
            })
            .collect();
        let last = passes.last().map(|(step, _, _)| *step);
        let result = match last {
            Some(_) => field(Field::Result),
            None => voxelized.image.clone(),
        };
        let kept_preview = preview.map(|step| (step, field(Field::Preview)));
        let kept: Vec<(usize, Handle<Image>)> = last
            .map(|step| (step, result.clone()))
            .into_iter()
            .chain(kept_preview.clone())
            .collect();

        outputs.generation += 1;
        let generation = outputs.generation;
        // From now on the GPU may be writing them.
        for (_, image) in &kept {
            outputs.written.insert(image.id(), generation);
            outputs.unmeasured.insert(image.id());
        }

        status.error = error;
        status.steps = steps
            .into_iter()
            .map(|(_, plan)| match plan {
                StepPlan::Pass(error) => error,
                StepPlan::Run { .. } => None,
            })
            .collect();
        status.requested = Some(keys);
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
                .map(|(step, image)| (*step, image.id()))
                .collect(),
            measure: kept.iter().map(|(_, image)| image.id()).collect(),
            source: voxelized.image.clone(),
            generation,
            // At first, twice the voxelized mesh's: steps that add surface need more.
            capacity: outputs
                .capacity
                .unwrap_or_else(|| voxelized.bricks.saturating_mul(2))
                .clamp(1, limit.most()),
        });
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
            texture,
            source,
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
            Some((probe, images)) => {
                probe.start();
                outputs.measuring.push((pending.generation, probe, images));
            }
            // Nothing measures them: trusted as distances, as the measure's absence says.
            None => {
                let ones = vec![1.0; pending.measure.len()];
                outputs.measured(pending.generation, &pending.measure, Some(ones));
            }
        }
        outputs.previewed = pending.preview.clone();
        outputs.mesh = Some(pending.source.clone());
        sdf.grid = pending.grid;
        sdf.sdf = pending.result.clone();
        sdf.texture = Some(texture);
        sdf.source_texture = Some(source);
        sdf.recipe = pending.recipe.clone();
        sdf.kept = kept;
        sdf.replay = Some(replay);
        sdf.fields = fields;
        count.start();
        outputs
            .counting
            .push((pending.generation, pending.capacity, count));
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
/// in its mesh and its steps, at most, given the resolution set and the most bricks a
/// field may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    Keep,
    /// Coarser, to fit.
    Coarsen(u32),
    /// Back to the resolution set, where they now fit.
    Restore,
}

fn fit(current: u32, set: u32, bricks: u32, most: u32) -> Fit {
    if bricks > most {
        Fit::Coarsen(Coarsened::refit(current, bricks, most))
    } else if current < set && Coarsened::finest(current, bricks, most) >= set {
        Fit::Restore
    } else {
        Fit::Keep
    }
}

/// On an entity voxelized back at the resolution set, the steps it was for: it is not
/// restored again for the same steps, should the mesh, sampled finer, not fit after all.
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
);

/// Reads back the most bricks each run's steps asked for. The resolution follows what the
/// latest run needs, its mesh's bricks and its steps': coarser when they pass the brick
/// limit, and back to the resolution set when they fit there, once for the same steps. At
/// the same resolution, a run that needed more than its pools held runs again with room.
fn read_counts(
    mut commands: Commands,
    limit: BrickLimit,
    set: Res<VoxelResolution>,
    mut query: Query<Counted>,
) {
    let Some(device) = limit.device() else {
        return;
    };
    let device = device.wgpu_device();
    let most = limit.most();
    for (entity, mut outputs, mut status, voxelized, coarsened, restored) in query.iter_mut() {
        let latest = outputs.generation;
        let mut overflowed = None;
        let mut needed = None;
        outputs
            .counting
            .retain(|&(generation, capacity, ref count)| {
                let Some(found) = count.poll(device) else {
                    return true;
                };
                match found {
                    Ok(bricks) => {
                        if bricks > capacity {
                            overflowed = overflowed.max(Some(bricks));
                        }
                        // An older run's steps are not the ones asked for now.
                        if generation == latest {
                            needed = Some(bricks);
                        }
                    }
                    Err(error) => error!(
                        "Cannot read back how many bricks entity {entity:?}'s steps took: {error}"
                    ),
                }
                false
            });
        let current = voxelized.resolution();
        let resolution = needed.map_or(Fit::Keep, |steps| {
            fit(current, set.0, steps.max(voxelized.bricks), most)
        });
        let keys = status.requested.clone();
        // Restored once for the same steps, and only from a resolution coarsened to fit.
        let restorable = coarsened.is_some()
            && keys.is_some()
            && restored.is_none_or(|restored| Some(&restored.0) != keys.as_ref());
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
                let bricks = needed.unwrap_or_default().max(voxelized.bricks);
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
                    set.0
                );
                commands
                    .entity(entity)
                    .remove::<(VoxelizedSdf, Coarsened)>()
                    .insert(Restored(keys.expect("checked above")));
                continue;
            }
            Fit::Keep => {}
        }
        let Some(bricks) = overflowed else {
            continue;
        };
        // A little more than asked for, so a value dragged a little further fits too.
        let capacity = bricks.saturating_add(bricks / 4).min(most);
        info!(
            "Entity {entity:?}'s steps took {bricks} bricks; running them again with room for \
             {capacity}."
        );
        outputs.capacity = Some(outputs.capacity.unwrap_or(0).max(capacity));
        // Asked for again, as if its steps had changed.
        status.requested = None;
    }
}

/// Reads back each measure of how steep a run's images are that has arrived. An image whose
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
        outputs.measuring.retain(|(generation, probe, images)| {
            match probe.poll(device.wgpu_device()) {
                None => return true,
                Some(Ok(found)) => arrived.push((*generation, images.clone(), Some(found))),
                Some(Err(error)) => {
                    error!("Cannot measure how steep entity {entity:?}'s fields are: {error}");
                    arrived.push((*generation, images.clone(), None));
                }
            }
            false
        });
        for (generation, images, found) in arrived {
            outputs.measured(generation, &images, found);
        }
    }
}

/// Points the preview at the chosen step's output, once a run has kept it, and says how
/// steep it and the result are. An image a run has been asked to write since it was last
/// measured is marched as carefully as any field is, and reported as last measured, or as
/// a distance before its first measure.
fn update_preview(mut query: Query<(&mut SdfData, &StepOutputs, Option<&SdfPipeline>)>) {
    for (mut sdf, outputs, pipeline) in query.iter_mut() {
        let asked = pipeline.and_then(|pipeline| pipeline.preview);
        let preview = match shown(&outputs.running, asked) {
            Shown::Result => sdf.sdf.clone(),
            Shown::Mesh => outputs.mesh.clone().unwrap_or_else(|| sdf.preview.clone()),
            Shown::Step(step) => match &outputs.previewed {
                Some((kept, image)) if *kept == step => image.clone(),
                // Until a run keeps it, the preview shows what it showed.
                _ => sdf.preview.clone(),
            },
        };
        // Not measured: the voxelized mesh, which is a true distance, or not back yet.
        let measured = |image: &Handle<Image>| *outputs.steepness.get(&image.id()).unwrap_or(&1.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The resolution follows the bricks a run needs: coarser past the limit, back to the
    /// one set once they fit there with room to spare, and otherwise kept, so a little
    /// more or less does not voxelize the mesh again.
    #[test]
    fn the_resolution_follows_the_bricks_a_run_needs() {
        assert_eq!(fit(512, 512, 400_000, 100_000), Fit::Coarsen(243));
        assert_eq!(fit(512, 512, 90_000, 100_000), Fit::Keep);
        // At 256, a quarter of the bricks they would take at 512.
        assert_eq!(fit(256, 512, 20_000, 100_000), Fit::Restore);
        assert_eq!(fit(256, 512, 24_000, 100_000), Fit::Keep);
        assert_eq!(fit(256, 512, 90_000, 100_000), Fit::Keep);
    }

    fn image(n: u128) -> AssetId<Image> {
        AssetId::Uuid {
            uuid: bevy::asset::uuid::Uuid::from_u128(n),
        }
    }

    /// `outputs` once run `generation` has been asked to write `images`, as `queue_runs`
    /// leaves them.
    fn ask_to_write(outputs: &mut StepOutputs, generation: u64, images: &[AssetId<Image>]) {
        for &image in images {
            outputs.written.insert(image, generation);
            outputs.unmeasured.insert(image);
        }
    }

    #[test]
    fn an_image_asked_to_be_written_again_waits_for_its_own_measure() {
        let (a, b) = (image(1), image(2));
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
        let a = image(1);
        let mut outputs = StepOutputs::default();
        ask_to_write(&mut outputs, 1, &[a]);
        ask_to_write(&mut outputs, 2, &[a]);
        outputs.measured(2, &[a], Some(vec![3.0]));
        outputs.measured(1, &[a], Some(vec![8.0]));
        assert_eq!(outputs.steepness[&a], 3.0);
        assert!(outputs.unmeasured.is_empty());
    }

    #[test]
    fn a_measure_that_fails_leaves_the_image_unmeasured_and_its_last_measure_reported() {
        let a = image(1);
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

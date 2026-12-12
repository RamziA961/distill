//! Runs each entity's pipeline in the render world, from its voxelized mesh to its SDF.
//!
//! Every step that runs writes its own image and keeps it, so a change reruns from the
//! first step it touches: a step's key covers what it computes, and a step reruns when its
//! key or any key before it changes. A step switched off, or one that cannot run, passes
//! its input through without a pass of its own. The mesh is voxelized again only when its
//! grid changes, as the room its steps need does; every step then runs again. After each
//! run, a check of the result's faces says whether the result reaches the grid's edge.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use bevy::{
    ecs::system::{
        SystemParamItem,
        lifetimeless::{Read, SRes},
    },
    prelude::*,
    render::{
        RenderApp,
        render_asset::RenderAssets,
        render_resource::{Texture, TextureUsages},
        renderer::RenderDevice,
        texture::GpuImage,
    },
};
use distill_core::SdfGrid;
use distill_gpu::{
    FaceCheck, FaceProbe, Script, ScriptError, ScriptStep, SteepnessCheck, SteepnessProbe,
};

use super::{Pipeline, SdfPipeline};
use crate::{
    GridRoom, MAX_MARCH_STEEPNESS, ScriptSource, ScriptSystems, Scripts, VoxelizationSystems,
    VoxelizedSdf,
    render_jobs::{Encoder, JobsDone, RenderJob, add_render_jobs},
    sdf::{SdfData, sdf_image},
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
    /// The step the last run started from.
    last_run_from: Option<usize>,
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

    /// The step the last run started from: steps before it kept their outputs. `None`
    /// before the first run.
    pub fn last_run_from(&self) -> Option<usize> {
        self.last_run_from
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

/// The images each step wrote: its own for a step that runs, its input for one that
/// passes it through. Kept so later runs can start partway.
#[derive(Component, Default)]
struct StepOutputs {
    /// The grid the images are for; a new grid needs new images.
    grid: Option<SdfGrid>,
    /// Each running step's own image, by step; created when the step first runs.
    own: Vec<Option<Handle<Image>>>,
    /// The image holding each step's result after the last completed run, by step.
    results: Vec<Handle<Image>>,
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

/// A pass the main world wants run, until the render world reports back.
#[derive(Component, Clone)]
struct PendingRun {
    keys: Vec<StepKey>,
    from: usize,
    grid: SdfGrid,
    /// Whether to check the result's faces: only for an entity whose grid makes room.
    check_faces: bool,
    passes: Vec<Pass>,
    /// The image holding each step's result once this run is done, by step.
    results: Vec<Handle<Image>>,
    /// The pipeline's result: the last step's, or the voxelized mesh without steps.
    result: Handle<Image>,
    /// The voxelized mesh the pipeline starts from.
    source: Handle<Image>,
    /// Which run this is, as [`StepOutputs::generation`] counts them.
    generation: u64,
}

#[derive(Clone)]
struct Pass {
    step: usize,
    script: Arc<Script>,
    values: Vec<(String, f64)>,
    source: AssetId<Image>,
    target: AssetId<Image>,
}

/// Running an entity's [`PendingRun`]: its passes, in order, into one encoder.
struct Run;

/// What the main world hears once a run is submitted.
struct RunDone {
    keys: Vec<StepKey>,
    /// The voxelized mesh the run started from, which tells runs on another grid apart.
    started_from: AssetId<Image>,
    texture: Texture,
    /// The voxelized mesh's texture, and each step's result's, by step.
    source: Texture,
    steps: Vec<Texture>,
    /// Steps the GPU refused, which passed their input through instead.
    errors: Vec<(usize, ScriptError)>,
    /// The check of the result's faces, if one was asked for, to read back once submitted.
    faces: Option<FaceProbe>,
    /// How steep each image the run wrote is, to read back once submitted, with the images.
    steepness: Option<(SteepnessProbe, Vec<AssetId<Image>>)>,
}

struct RunJob {
    keys: Vec<StepKey>,
    passes: Vec<Pass>,
    grid: SdfGrid,
    check_faces: bool,
    result: AssetId<Image>,
    source: AssetId<Image>,
    results: Vec<AssetId<Image>>,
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
    /// A run asked for later replaces one not yet extracted: other steps, or the same
    /// steps on a new grid, which starts from a new voxelized mesh.
    type Key = (Vec<StepKey>, AssetId<Image>);
    type Job = RunJob;
    type Done = RunDone;
    type Param = (
        SRes<RenderAssets<GpuImage>>,
        Option<SRes<GpuFaceCheck>>,
        Option<SRes<GpuSteepnessCheck>>,
    );

    const LABEL: &'static str = "distill pipeline";

    fn key(run: &&PendingRun) -> (Vec<StepKey>, AssetId<Image>) {
        (run.keys.clone(), run.source.id())
    }

    fn job(run: &PendingRun) -> RunJob {
        RunJob {
            keys: run.keys.clone(),
            passes: run.passes.clone(),
            grid: run.grid,
            check_faces: run.check_faces,
            result: run.result.id(),
            source: run.source.id(),
            results: run.results.iter().map(Handle::id).collect(),
        }
    }

    fn record(
        job: &mut RunJob,
        (images, face_check, steepness_check): &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<RunDone> {
        let pass_images: Vec<_> = job
            .passes
            .iter()
            .map(|pass| Some((images.get(pass.source)?, images.get(pass.target)?)))
            .collect::<Option<_>>()?;
        let result = images.get(job.result)?;
        let source = images.get(job.source)?.texture.clone();
        let steps = job
            .results
            .iter()
            .map(|id| Some(images.get(*id)?.texture.clone()))
            .collect::<Option<_>>()?;
        let mut errors = Vec::new();
        for (pass, (source, target)) in job.passes.iter().zip(pass_images) {
            let values: Vec<_> = pass.values.iter().map(|(n, v)| (n.as_str(), *v)).collect();
            match ScriptStep::new(device.wgpu_device(), &pass.script, &values) {
                Ok(step) => step.run(
                    device.wgpu_device(),
                    encoder.get(),
                    &job.grid,
                    &source.texture_view,
                    &target.texture_view,
                ),
                Err(error) => {
                    // Checked before it got here, so this is the GPU refusing the script.
                    // Pass the input through, as a step that cannot run does.
                    encoder.get().copy_texture_to_texture(
                        source.texture.as_image_copy(),
                        target.texture.as_image_copy(),
                        source.texture.size(),
                    );
                    errors.push((pass.step, error));
                }
            }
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
        let measured: Vec<_> = job.passes.iter().map(|pass| pass.target).collect();
        let steepness = steepness_check.as_ref().and_then(|check| {
            let views: Vec<_> = measured
                .iter()
                .map(|id| Some(&images.get(*id)?.texture_view))
                .collect::<Option<_>>()?;
            let probe = check.0.record(
                device.wgpu_device(),
                encoder.get(),
                &job.grid,
                &views.iter().map(|view| &***view).collect::<Vec<_>>(),
            )?;
            Some((probe, measured))
        });
        Some(RunDone {
            keys: job.keys.clone(),
            started_from: job.source,
            faces,
            steepness,
            texture: result.texture.clone(),
            source,
            steps,
            errors,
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
                step_textures: Vec::new(),
            },
            PipelineStatus::default(),
            StepOutputs::default(),
        ));
    }
}

/// The first step whose key differs, or where one list ends; `None` if they are the same.
fn first_change(old: &[StepKey], new: &[StepKey]) -> Option<usize> {
    old.iter()
        .zip(new)
        .position(|(old, new)| old != new)
        .or((old.len() != new.len()).then(|| old.len().min(new.len())))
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

fn queue_runs(
    mut commands: Commands,
    pipelines: Res<Assets<Pipeline>>,
    scripts: Res<Scripts>,
    sources: Res<Assets<ScriptSource>>,
    asset_server: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    mut query: Query<RunState>,
) {
    for (entity, voxelized, mut status, mut outputs, pipeline, pending, room) in query.iter_mut() {
        if !voxelized.is_voxelized() {
            settle(&mut status, false);
            continue;
        }
        // A new grid: every step runs again, into images of its size.
        if outputs.grid != Some(voxelized.grid) {
            outputs.grid = Some(voxelized.grid);
            outputs.own.clear();
            outputs.steepness.clear();
            outputs.unmeasured.clear();
            outputs.written.clear();
            outputs.measuring.clear();
            status.requested = None;
        }
        let Some(Wanted { error, steps }) =
            wanted_steps(pipeline, &pipelines, &scripts, &sources, &asset_server)
        else {
            settle(&mut status, false);
            continue;
        };
        let keys: Vec<StepKey> = steps.iter().map(|(key, _)| key.clone()).collect();
        let from = match &status.requested {
            None => 0,
            Some(requested) => match first_change(requested, &keys) {
                Some(from) => from,
                None => {
                    let compiled =
                        scripts_compiled(pipeline, &pipelines, &scripts, &sources, &asset_server);
                    let room_settled = room.is_none_or(GridRoom::is_settled);
                    let measured = outputs.measuring.is_empty();
                    settle(
                        &mut status,
                        pending.is_none() && compiled && room_settled && measured,
                    );
                    continue;
                }
            },
        };
        settle(&mut status, false);
        // A run asked for but not yet done must still happen from where it started, unless
        // it was on a grid since replaced.
        let from = pending
            .filter(|pending| pending.grid == voxelized.grid)
            .map_or(from, |pending| pending.from.min(from));

        let grid = voxelized.grid;
        outputs.generation += 1;
        let generation = outputs.generation;
        outputs.own.resize(steps.len(), None);
        let mut input = voxelized.image.clone();
        let mut passes = Vec::new();
        let mut results = Vec::with_capacity(steps.len());
        let mut step_errors = Vec::with_capacity(steps.len());
        for (step, (_, plan)) in steps.into_iter().enumerate() {
            match plan {
                StepPlan::Pass(error) => step_errors.push(error),
                StepPlan::Run { script, values } => {
                    let own = outputs.own[step]
                        .get_or_insert_with(|| {
                            // Copied into if the GPU refuses the step.
                            images.add(sdf_image(&grid, TextureUsages::COPY_DST))
                        })
                        .clone();
                    if step >= from {
                        // From now on the GPU may be writing it.
                        outputs.written.insert(own.id(), generation);
                        outputs.unmeasured.insert(own.id());
                        passes.push(Pass {
                            step,
                            script,
                            values,
                            source: input.id(),
                            target: own.id(),
                        });
                    }
                    input = own;
                    step_errors.push(None);
                }
            }
            results.push(input.clone());
        }

        status.error = error;
        status.steps = step_errors;
        status.requested = Some(keys.clone());
        commands.entity(entity).insert(PendingRun {
            keys,
            from,
            grid,
            check_faces: room.is_some(),
            passes,
            results,
            result: input,
            source: voxelized.image.clone(),
            generation,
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
            keys,
            started_from,
            texture,
            source,
            steps,
            errors,
            faces,
            steepness,
        },
    ) in done.take()
    {
        // The entity may have been despawned meanwhile.
        let Ok((mut sdf, mut status, mut outputs, pending, room)) = query.get_mut(entity) else {
            continue;
        };
        // Only the run asked for last says what the SDF now is; an earlier one that
        // finished first is followed by it.
        let Some(pending) =
            pending.filter(|pending| pending.keys == keys && pending.source.id() == started_from)
        else {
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
                let images: Vec<_> = pending.passes.iter().map(|pass| pass.target).collect();
                let ones = vec![1.0; images.len()];
                outputs.measured(pending.generation, &images, Some(ones));
            }
        }
        sdf.grid = pending.grid;
        sdf.sdf = pending.result.clone();
        sdf.texture = Some(texture);
        sdf.source_texture = Some(source);
        sdf.step_textures = steps;
        outputs.results = pending.results.clone();
        status.last_run_from = Some(pending.from);
        for (step, error) in errors {
            error!("Cannot run step {step} of the pipeline on entity {entity:?}:\n{error}");
            if let Some(slot) = status.steps.get_mut(step) {
                *slot = Some(error.into());
            }
        }
        commands.entity(entity).remove::<PendingRun>();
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

/// Points the preview at the chosen step's output, and says how steep it and the result
/// are. An image a run has been asked to write since it was last measured is marched as
/// carefully as any field is, and reported as last measured, or as a distance before its
/// first measure.
fn update_preview(mut query: Query<(&mut SdfData, &StepOutputs, Option<&SdfPipeline>)>) {
    for (mut sdf, outputs, pipeline) in query.iter_mut() {
        let preview = pipeline
            .and_then(|pipeline| pipeline.preview)
            .and_then(|step| outputs.results.get(step))
            .unwrap_or(&sdf.sdf)
            .clone();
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

    fn script(values: &[(&str, f64)]) -> StepKey {
        StepKey::Script {
            script: AssetId::default(),
            revision: 1,
            values: values
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_bits()))
                .collect(),
        }
    }

    #[test]
    fn a_run_starts_at_the_first_changed_step() {
        let old = [script(&[]), script(&[("a", 1.0)]), StepKey::Pass];
        let new = [script(&[]), script(&[("a", 2.0)]), StepKey::Pass];
        assert_eq!(first_change(&old, &new), Some(1));
        assert_eq!(first_change(&old, &old), None);
    }

    #[test]
    fn added_and_removed_steps_change_from_where_the_lists_part() {
        let two = [script(&[]), StepKey::Pass];
        assert_eq!(first_change(&two, &two[..1]), Some(1));
        assert_eq!(first_change(&two[..1], &two), Some(1));
        assert_eq!(first_change(&[], &two), Some(0));
    }
}

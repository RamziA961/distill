//! The SDF an entity ends up with, which the preview, export and snapshots read.

use std::sync::{
    Arc, Weak,
    atomic::{AtomicU64, Ordering},
};

use bevy::{
    platform::collections::HashMap,
    prelude::*,
    render::{
        render_resource::CommandEncoder,
        renderer::{RenderDevice, RenderQueue},
    },
};
use distill_core::{SdfGrid, SparseField};

use crate::preview::FieldBinding;
use distill_gpu::{
    Band, BrickTally, LookStep, PendingSparseRead, ReadbackError, Script, ScriptError, ScriptStep,
    SparseSdf, StepRunner,
};

/// Names a field of a pipeline, which the render world holds in [`SparseFields`]: the
/// voxelized mesh's, or one steps write. The render world forgets the field once every
/// handle to it is dropped.
#[derive(Clone, Debug)]
pub struct FieldHandle(Arc<FieldId>);

/// What a field is known by, which keeps nothing: see [`FieldHandle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FieldId(u64);

impl FieldHandle {
    /// A name no other field has.
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(Arc::new(FieldId(NEXT.fetch_add(1, Ordering::Relaxed))))
    }

    pub fn id(&self) -> FieldId {
        *self.0
    }
}

impl PartialEq for FieldHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for FieldHandle {}

/// The sparse fields of every pipeline, in the render world: the voxelized mesh's,
/// written by the voxelizer, and the fields steps write.
#[derive(Resource, Default)]
pub struct SparseFields(HashMap<FieldId, (Weak<FieldId>, Arc<SparseSdf>)>);

impl SparseFields {
    /// How many fields it holds, across every pipeline.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Holds `field` as `handle`'s, until every handle to it is dropped.
    pub(crate) fn insert(&mut self, handle: &FieldHandle, field: Arc<SparseSdf>) {
        self.0
            .insert(handle.id(), (Arc::downgrade(&handle.0), field));
    }

    pub(crate) fn get(&self, id: FieldId) -> Option<&Arc<SparseSdf>> {
        Some(&self.0.get(&id)?.1)
    }

    /// Forgets the fields no handle names any more.
    pub(crate) fn forget_dropped(&mut self) {
        self.0.retain(|_, (named, _)| named.strong_count() > 0);
    }
}

/// What runs steps from one sparse field into another.
pub(crate) struct GpuSteps {
    runner: StepRunner,
    /// What a step that cannot run does instead: pass its input through, in a run and in
    /// a rough look.
    identity: ScriptStep,
    identity_look: LookStep,
}

impl GpuSteps {
    pub(crate) fn new(device: &RenderDevice) -> Result<Self, String> {
        let device = device.wgpu_device();
        let runner = StepRunner::new(device).map_err(|e| e.to_string())?;
        let (identity, identity_look) =
            Script::compile("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }")
                .and_then(|script| {
                    Ok((
                        ScriptStep::new(device, &runner, &script, &[])?,
                        LookStep::new(device, &runner, &script, &[])?,
                    ))
                })
                .map_err(|e| e.to_string())?;
        Ok(Self {
            runner,
            identity,
            identity_look,
        })
    }

    /// Records running `script` with `values` from `input`, which holds `input_band`, into
    /// `output`, its values held in bricks as far from its surface as `band` says, and counting the bricks it asks
    /// for into `tally` if given. A script the GPU refuses passes its input through, and
    /// its error is returned.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run(
        &self,
        device: &RenderDevice,
        encoder: &mut CommandEncoder,
        script: &Script,
        values: &[(String, f64)],
        input: &SparseSdf,
        input_band: Band,
        output: &SparseSdf,
        band: Band,
        tally: Option<&mut BrickTally>,
    ) -> Result<(), ScriptError> {
        let built = self.build(device, script, values);
        let device = device.wgpu_device();
        let step = built.as_ref().unwrap_or(&self.identity);
        self.runner
            .run(device, encoder, step, input, input_band, output, band);
        if let Some(tally) = tally {
            tally.record(encoder, output);
        }
        built.map(|_| ())
    }

    /// Records running `script` with `values` from `input` into `output` at their cells'
    /// corners alone, nudging what it reads by `nudge`: see [`StepRunner::run_corners`]. A
    /// script the GPU refuses passes its input through, and its error is returned.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_corners(
        &self,
        device: &RenderDevice,
        encoder: &mut CommandEncoder,
        script: &Script,
        values: &[(String, f64)],
        input: &SparseSdf,
        output: &SparseSdf,
        nudge: f32,
    ) -> Result<(), ScriptError> {
        let device = device.wgpu_device();
        let built = LookStep::new(device, &self.runner, script, &borrowed(values));
        let step = built.as_ref().unwrap_or(&self.identity_look);
        self.runner
            .run_corners(device, encoder, step, input, output, nudge);
        built.map(|_| ())
    }

    /// The step running `script` with `values`, or why the GPU refuses it.
    fn build(
        &self,
        device: &RenderDevice,
        script: &Script,
        values: &[(String, f64)],
    ) -> Result<ScriptStep, ScriptError> {
        ScriptStep::new(
            device.wgpu_device(),
            &self.runner,
            script,
            &borrowed(values),
        )
    }
}

/// `values` as steps are built with them.
fn borrowed(values: &[(String, f64)]) -> Vec<(&str, f64)> {
    values.iter().map(|(n, v)| (n.as_str(), *v)).collect()
}

impl std::fmt::Debug for GpuSteps {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("GpuSteps").finish_non_exhaustive()
    }
}

/// How a run computed its steps' outputs, so one it did not keep can be computed again as
/// it was: from the voxelized mesh's sparse field, by what runs steps, into fields of the
/// run's capacity, the cells past it left without a brick as in the run.
#[derive(Clone, Debug)]
pub(crate) struct Replay {
    pub(crate) source: Arc<SparseSdf>,
    /// How far from its surface the voxelized mesh holds values in bricks.
    pub(crate) source_band: Band,
    /// What runs the steps, if the GPU could build it: without, none ran.
    pub(crate) steps: Option<Arc<GpuSteps>>,
    pub(crate) capacity: u32,
}

/// The render world's [`GpuSteps`], shared with the main world, which reads back steps'
/// outputs that were not kept.
#[derive(Resource, Clone)]
pub(crate) struct SharedSteps(pub(crate) Arc<GpuSteps>);

/// What a step of a pipeline computes, so its output can be computed again when it is not
/// kept: its script, values and output's band, or `None` for a step that passes its input
/// through.
pub(crate) type StepRecipe = Option<(Arc<Script>, Vec<(String, f64)>, Band)>;

/// An entity's SDF: the grid it covers, in the mesh's space, and the field holding it. It is
/// the voxelized mesh after the entity's [`crate::SdfPipeline`], if it has one.
#[derive(Component, Debug)]
pub struct SdfData {
    pub grid: SdfGrid,
    /// The pipeline's result, which export and snapshots read.
    pub sdf: FieldHandle,
    /// What the preview draws: the result, or the output of the step
    /// [`crate::SdfPipeline::preview`] chooses.
    pub preview: FieldHandle,
    /// How steep the result is, as `distill_gpu::SteepnessCheck` measures it: about 1 for
    /// a true distance; over 1, a script has made the field steeper than a distance, so its
    /// values overstate how far the surface is. 1 until it has been measured.
    pub steepness: f32,
    /// How steep the field the preview draws is, as `steepness` is of the result, except
    /// that a field a run has been asked to write counts as [`crate::MAX_MARCH_STEEPNESS`]
    /// until a measure of what it now holds is back, so the preview never marches it by an
    /// old measure. `steepness` keeps the last measure meanwhile.
    pub preview_steepness: f32,
    /// How the last run computed its steps' outputs, to compute again one it did not keep,
    /// set once the GPU has been asked to run it; its source is the voxelized mesh's field.
    pub(crate) replay: Option<Replay>,
    /// The fields of the last run: the voxelized mesh's and each its steps wrote. The
    /// preview draws them.
    pub(crate) fields: std::collections::HashMap<FieldId, Arc<SparseSdf>>,
    /// What each step of the last run computes, by step, to compute a step's output again
    /// when it is not kept.
    pub(crate) recipe: Arc<[StepRecipe]>,
    /// The outputs of steps the last run kept, by the step that wrote them: the result's and
    /// the previewed step's. Others are computed again from the voxelized mesh when read.
    pub(crate) kept: Vec<(usize, Arc<SparseSdf>)>,
}

/// Which of a pipeline's fields: the voxelized mesh it starts from, a step's result, or the
/// pipeline's result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldAt {
    Source,
    /// As the step, counted from 0, leaves it.
    Step(usize),
    #[default]
    Result,
}

impl SdfData {
    /// The sparse field `preview` stands for, if a run has made it.
    pub(crate) fn preview_field(&self) -> FieldBinding {
        FieldBinding(self.fields.get(&self.preview.id()).cloned())
    }

    pub fn is_computed(&self) -> bool {
        self.replay.is_some()
    }

    /// How many steps' results there are to read back.
    pub fn steps(&self) -> usize {
        self.recipe.len()
    }

    /// Copies the SDF back to the CPU, blocking until the GPU is done. `None` until the
    /// SDF is computed.
    pub fn read_back(
        &self,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Result<SparseField, ReadbackError>> {
        self.read_back_at(FieldAt::Result, device, queue)
    }

    /// Copies the field `at` back to the CPU, blocking until the GPU is done. A step's
    /// output that is not kept is computed again first, which builds each step's pipeline.
    /// `None` until the SDF is computed, or for a step there is not.
    pub fn read_back_at(
        &self,
        at: FieldAt,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Result<SparseField, ReadbackError>> {
        Some(distill_gpu::read_sparse(
            device.wgpu_device(),
            queue,
            &*self.field_at(at, device, queue)?,
        ))
    }

    /// Starts copying the field `at` back to the CPU, without waiting for the GPU: see
    /// [`PendingSparseRead`]. A step's output that is not kept is computed again first,
    /// which builds each step's pipeline on the calling thread. `None` until the SDF is
    /// computed, or for a step there is not.
    pub fn start_read_back_at(
        &self,
        at: FieldAt,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<PendingSparseRead> {
        Some(distill_gpu::start_read_sparse(
            device.wgpu_device(),
            queue,
            &*self.field_at(at, device, queue)?,
        ))
    }

    /// The field `at`, computed again from the voxelized mesh if it is a step's that is not
    /// kept; the work to compute it is submitted to `queue`.
    fn field_at(
        &self,
        at: FieldAt,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Arc<SparseSdf>> {
        let Replay {
            source,
            source_band,
            steps,
            capacity,
        } = self.replay.clone()?;
        let step = match at {
            FieldAt::Source => return Some(source),
            FieldAt::Result => return self.fields.get(&self.sdf.id()).cloned(),
            FieldAt::Step(step) => step,
        };
        if step >= self.recipe.len() {
            return None;
        }
        // The last step up to it that runs wrote its output; without one, it is the mesh.
        let Some(last) = (0..=step).rev().find(|&s| self.recipe[s].is_some()) else {
            return Some(source);
        };
        if let Some((_, field)) = self.kept.iter().find(|(s, _)| *s == last) {
            return Some(field.clone());
        }
        let steps = steps?;
        // From the voxelized mesh, never from a kept output: a run asked for since the last
        // one heard of may be writing those over with its own steps' outputs.
        let spare = [(); 2].map(|()| {
            SparseSdf::new(device.wgpu_device(), &self.grid, capacity)
                .map(Arc::new)
                .expect("the run made fields as large")
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut input = source;
        let mut input_band = source_band;
        let running = self.recipe[..=last].iter().flatten();
        for (index, (script, values, band)) in running.enumerate() {
            // Each writes the spare the one before did not, giving bricks to the cells the
            // run's did, which the step's input, its own corners and its band decide. One
            // the GPU refuses passes its input through, as in the run.
            let output = spare[index % 2].clone();
            _ = steps.run(
                device,
                &mut encoder,
                script,
                values,
                &input,
                input_band,
                &output,
                *band,
                None,
            );
            input = output;
            input_band = *band;
        }
        queue.submit([encoder.finish()]);
        Some(input)
    }
}

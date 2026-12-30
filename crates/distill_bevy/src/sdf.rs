//! The SDF that an entity ends up with. The preview, exports and snapshots read it.

use std::sync::{
    Arc, Weak,
    atomic::{AtomicU64, Ordering},
};

use bevy::{
    platform::collections::HashMap,
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_core::{SdfGrid, SparseField};

use crate::{
    gpu::slabs::submit_in_parts,
    preview::FieldBinding,
    steps::{GpuSteps, StepProgram},
};
use distill_gpu::{Band, PendingSparseRead, ReadbackError, SparseSdf};

/// Stands for a field that is on the GPU, for use in the main world. The render world finds the
/// field with it, in [`SparseFields`]. Once every handle to a field is gone, the field is freed.
#[derive(Clone, Debug)]
pub struct FieldHandle(Arc<FieldId>);

/// The ID of a field. Unlike a [`FieldHandle`], it does not keep the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FieldId(u64);

impl FieldHandle {
    /// An ID that no other field has.
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(Arc::new(FieldId(NEXT.fetch_add(1, Ordering::Relaxed))))
    }

    /// The field's ID, which does not keep the field.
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

/// All the fields that are on the GPU, in the render world. Look one up with its [`FieldHandle`].
#[derive(Resource, Default)]
pub struct SparseFields(HashMap<FieldId, (Weak<FieldId>, Arc<SparseSdf>)>);

impl SparseFields {
    /// The number of fields, over all pipelines.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are no fields.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Stores `field` for `handle`, until every handle to it has been dropped.
    pub(crate) fn insert(&mut self, handle: &FieldHandle, field: Arc<SparseSdf>) {
        self.0
            .insert(handle.id(), (Arc::downgrade(&handle.0), field));
    }

    pub(crate) fn get(&self, id: FieldId) -> Option<&Arc<SparseSdf>> {
        Some(&self.0.get(&id)?.1)
    }

    /// Forgets the fields that no handle refers to any more.
    pub(crate) fn forget_dropped(&mut self) {
        self.0.retain(|_, (named, _)| named.strong_count() > 0);
    }
}

/// How a run computed the outputs of its steps, so that an output that it did not keep can be
/// computed again in exactly the same way. This starts from the sparse field of the voxelized
/// mesh, and writes fields with the same capacity as in the run. Cells past that capacity are
/// left without a brick, as they were in the run.
#[derive(Clone, Debug)]
pub(crate) struct Replay {
    pub(crate) source: Arc<SparseSdf>,
    /// How far from its surface the voxelized mesh holds values in bricks.
    pub(crate) source_band: Band,
    /// What runs the steps.
    pub(crate) steps: Arc<GpuSteps>,
    pub(crate) capacity: u32,
}

/// What a step of a pipeline computes: its program, and the band of its output. This is used to
/// compute an output again that was not kept. It is `None` for a step that passes its input
/// through.
pub(crate) type StepRecipe = Option<(Arc<StepProgram>, Band)>;

/// The finished field of a model: what the preview draws, and what is measured and exported.
///
/// It is the result of the entity's [`SdfPipeline`](crate::SdfPipeline) or, if it has none, its
/// mesh as a field. The field itself is on the GPU. To get it on the CPU, use
/// [`Self::start_read_back_at`], which does not wait, or [`Self::read_back`].
#[derive(Component, Debug)]
pub struct SdfData {
    /// Where the voxels are.
    pub grid: SdfGrid,
    /// The pipeline's result, which exports and snapshots read.
    pub sdf: FieldHandle,
    /// What the preview draws: the result, or the output of the step that
    /// [`crate::SdfPipeline::preview`] chooses.
    pub preview: FieldHandle,
    /// How steep the result is, as `distill_gpu::SteepnessCheck` measures it. A true distance is
    /// about 1. If it is more than 1, a script has made the field steeper than a distance, so
    /// its values say that the surface is further away than it is. This is 1 until it has been
    /// measured.
    pub steepness: f32,
    /// How steep the field is that the preview draws. This is measured in the same way as
    /// `steepness`, with one difference. If a run has been asked to write the field, this is the
    /// steepest value that the preview allows for until the new content has been measured, so that
    /// the preview never uses an outdated measurement. In that time, `steepness` keeps the last
    /// measurement.
    pub preview_steepness: f32,
    /// How the last run computed the outputs of its steps, to compute those again that it did
    /// not keep. This is set once the GPU has been asked to run it. It starts from the field of
    /// the voxelized mesh.
    pub(crate) replay: Option<Replay>,
    /// The fields of the last run, which the preview draws: that of the voxelized mesh, and each
    /// one that its steps wrote.
    pub(crate) fields: std::collections::HashMap<FieldId, Arc<SparseSdf>>,
    /// What each step of the last run computes, by step, to compute an output again that was not
    /// kept.
    pub(crate) recipe: Arc<[StepRecipe]>,
    /// The outputs that the last run kept, by the step that wrote them. These are the result and
    /// the output of the previewed step. Others are computed again from the voxelized mesh when
    /// they are read.
    pub(crate) kept: Vec<(usize, Arc<SparseSdf>)>,
}

/// Which field of a model to read: the mesh as it was before any step, the output of one step, or
/// the result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FieldAt {
    /// The mesh as a field, before any step has run.
    Source,
    /// The output of this step, counted from 0.
    Step(usize),
    /// The output of the last step.
    #[default]
    Result,
}

impl SdfData {
    /// The sparse field that `preview` refers to, if a run has made it.
    pub(crate) fn preview_field(&self) -> FieldBinding {
        FieldBinding(self.fields.get(&self.preview.id()).cloned())
    }

    /// Whether a run has computed the result on the current grid. This is false again after the
    /// mesh has been voxelized anew, until the steps have run on it.
    pub fn is_computed(&self) -> bool {
        self.replay.is_some()
    }

    /// The number of steps whose outputs can be read back.
    pub fn steps(&self) -> usize {
        self.recipe.len()
    }

    /// Copies the SDF back to the CPU, and waits until the GPU is done. Returns `None` if the
    /// SDF has not been computed yet.
    pub fn read_back(
        &self,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Result<SparseField, ReadbackError>> {
        self.read_back_at(FieldAt::Result, device, queue)
    }

    /// Copies the field `at` back to the CPU, and waits until the GPU is done. A step's output
    /// that was not kept is computed again first. Returns `None` if the SDF has not been
    /// computed yet, or if there is no such step.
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
    /// [`PendingSparseRead`]. A step's output that was not kept is computed again first. Returns
    /// `None` if the SDF has not been computed yet, or if there is no such step.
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

    /// The field `at`. If it is a step's output that was not kept, it is computed again from the
    /// voxelized mesh, and this work is submitted to `queue`.
    fn field_at(
        &self,
        at: FieldAt,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Arc<SparseSdf>> {
        let replay = self.replay.as_ref()?;
        let step = match at {
            FieldAt::Source => return Some(replay.source.clone()),
            FieldAt::Result => return self.fields.get(&self.sdf.id()).cloned(),
            FieldAt::Step(step) => step,
        };
        if step >= self.recipe.len() {
            return None;
        }
        // The output was written by the last step that runs, up to and including this one. If
        // there is none, it is the mesh.
        let last = (0..=step).rev().find(|&s| self.recipe[s].is_some());
        let kept = self.kept.iter().find(|(s, _)| Some(*s) == last);
        match kept {
            Some((_, field)) => Some(field.clone()),
            None => self.compute_again(step, device, queue),
        }
    }

    /// Computes the output of `step` again, and submits the work to `queue`. No run ever writes to
    /// the field that this returns, so it can be used for as long as needed. An output that was
    /// kept does not allow that. Returns `None` if the SDF has not been computed yet.
    pub(crate) fn compute_again(
        &self,
        step: usize,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Arc<SparseSdf>> {
        let Replay {
            source,
            source_band,
            steps,
            capacity,
        } = self.replay.clone()?;
        // Always start from the voxelized mesh, and never from an output that was kept. A newer
        // run may already be writing its own outputs over those.
        let spare = [(); 2].map(|()| {
            SparseSdf::new(device.wgpu_device(), &self.grid, capacity)
                .map(Arc::new)
                .expect("the run made fields as large")
        });
        let mut input = source;
        let mut input_band = source_band;
        let running = self.recipe[..=step].iter().flatten();
        for (index, (program, band)) in running.enumerate() {
            // Each step writes the spare field that the step before it did not write. It gives
            // bricks to the same cells as in the run, because these only depend on the step's
            // input, its own corners and its band. If the GPU refuses a step, it passes its
            // input through, as it did in the run.
            let output = spare[index % 2].clone();
            let (work, _) = steps.work(
                device,
                program,
                input.banded(input_band),
                output.banded(*band),
            );
            submit_in_parts(&work, device, queue);
            input = output;
            input_band = *band;
        }
        Some(input)
    }
}

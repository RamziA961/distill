//! A copy of the field the preview draws, read back from the GPU for the tools, and the
//! model's size and volume worked out from it.

use std::sync::Arc;

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
    tasks::{AsyncComputeTaskPool, Task, block_on, poll_once},
};
use distill_bevy::{
    FieldAt, PendingSparseRead, PipelineStatus, ReadbackError, SdfData, SdfPipeline, SectionView,
};
use distill_core::{Aabb, Field, SparseField};

use super::Measure;

/// What was last read of the field the preview draws: which model and step, a copy of it
/// while a tool is on, and whether it has changed since; and a read on its way.
#[derive(Resource, Default)]
pub(super) struct ModelField {
    read: Option<(Entity, FieldAt)>,
    pub(super) copy: Option<FieldCopy>,
    /// Set when the field has changed since it was last asked for: asked for again once
    /// the pipeline settles.
    stale: bool,
    /// Whether the last read failed: it is tried again only once the field changes.
    failed: bool,
    reading: Option<Reading>,
    /// How many copies have been taken, which numbers each.
    copies: u64,
}

pub(super) struct FieldCopy {
    pub(super) model: Entity,
    pub(super) field: Arc<SparseField>,
    /// Which copy this is, to tell it from the one before.
    pub(super) number: u64,
}

/// A read of the field, which neither waits for the GPU nor works through the values on
/// this thread: the copy is checked for each frame, and once it arrives another thread takes
/// the values out of it and works out their [`Totals`].
enum Reading {
    Copying(Box<PendingSparseRead>),
    Totalling(Task<Result<ReadField, ReadbackError>>),
}

/// A field read back, and its totals.
type ReadField = (Arc<SparseField>, Totals);

/// The size and volume of the model as the preview draws it, which the key shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Totals {
    /// The box around the solid, `None` when there is no solid.
    pub bounds: Option<Aabb>,
    pub volume: f32,
}

impl Totals {
    fn of(field: Option<Field>) -> Self {
        Self {
            bounds: field.and_then(|field| field.extent(&field.grid.bounds())),
            volume: field.map_or(0.0, |field| field.volume()),
        }
    }
}

/// The [`Totals`] of the open model.
#[derive(Resource, Default)]
pub struct ModelTotals {
    /// `None` until they are first worked out, and while no model is open.
    pub totals: Option<Totals>,
    /// Whether they are being worked out again, for a field that has changed.
    pub updating: bool,
    /// Whether they are of the model as it now stands, or as near as can be told.
    pub current: bool,
    /// While the section is on, the size of the rectangle around the solid it cuts.
    pub section: Option<Vec2>,
}

impl ModelField {
    /// Moves the read on its way along, if there is one, and gives the field's totals once
    /// it is in, keeping a copy of the field if `keep`.
    fn advance(&mut self, model: Entity, keep: bool, device: &RenderDevice) -> Option<Totals> {
        match self.reading.take()? {
            Reading::Copying(pending) => match pending.is_ready(device.wgpu_device()) {
                Ok(false) => self.reading = Some(Reading::Copying(pending)),
                Ok(true) => {
                    let task = AsyncComputeTaskPool::get().spawn(async move {
                        let read = Arc::new(pending.finish()?);
                        let totals = Totals::of(Some(Field::sparse(&read)));
                        Ok((read, totals))
                    });
                    self.reading = Some(Reading::Totalling(task));
                }
                Err(error) => self.fail(&error),
            },
            Reading::Totalling(mut task) => match block_on(poll_once(&mut task)) {
                None => self.reading = Some(Reading::Totalling(task)),
                Some(Ok((field, totals))) => {
                    self.copies += 1;
                    self.copy = keep.then_some(FieldCopy {
                        model,
                        field,
                        number: self.copies,
                    });
                    return Some(totals);
                }
                Some(Err(error)) => self.fail(&error),
            },
        }
        None
    }

    fn fail(&mut self, error: &ReadbackError) {
        error!("Cannot read the model's field back to measure it: {error}");
        self.failed = true;
    }
}

/// Reads the field the preview draws back from the GPU when it has changed and the
/// pipeline has settled, to work out its [`Totals`] and, while a tool or the section is on,
/// keep a copy in [`ModelField`].
#[allow(clippy::too_many_arguments)]
pub(super) fn read_field(
    measure: Res<Measure>,
    section: Res<SectionView>,
    models: Query<(Entity, &SdfData, &SdfPipeline, Option<&PipelineStatus>)>,
    changed: Query<(), Changed<SdfData>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut field: ResMut<ModelField>,
    mut totals: ResMut<ModelTotals>,
) {
    let field = field.as_mut();
    // A run landing, or another step previewed, changes it.
    if !changed.is_empty() {
        field.stale = true;
        field.failed = false;
    }
    // The copy is for the tools, and for the section's extent.
    let keep = measure.0.is_some() || section.enabled;
    if !keep {
        field.copy = None;
    }
    let Some((model, sdf, pipeline, status)) = models.iter().next() else {
        *field = ModelField::default();
        *totals = ModelTotals::default();
        return;
    };
    let at = pipeline.preview.map_or(FieldAt::Result, FieldAt::Step);
    // Another model or step is asked for at once, dropping a read of the last one.
    if field.read != Some((model, at)) {
        *field = ModelField::default();
        *totals = ModelTotals::default();
    }
    if let Some(found) = field.advance(model, keep, &device) {
        totals.totals = Some(found);
    }

    let settled = status.is_none_or(PipelineStatus::is_settled);
    // Read before, a field may not be whole, or is about to be replaced.
    let wanted = settled && (field.read.is_none() || field.stale || (keep && field.copy.is_none()));
    if wanted
        && field.reading.is_none()
        && !field.failed
        && let Some(pending) = sdf.start_read_back_at(at, &device, &queue)
    {
        field.reading = Some(Reading::Copying(Box::new(pending)));
        field.read = Some((model, at));
        // A change from here on is after this read.
        field.stale = false;
    }
    totals.updating = field.reading.is_some();
    totals.current =
        field.failed || (settled && !totals.updating && !field.stale && field.read.is_some());
}

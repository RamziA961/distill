//! A copy of the field that the preview draws, read back from the GPU for the tools, and the
//! model's size and volume, which are computed from it.

use std::sync::Arc;

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::{FieldAt, PipelineStatus, ReadbackError, SdfData, SdfPipeline, SectionView};
use distill_core::SparseField;

use super::Measure;
use crate::measure::{Reading, Totals};

/// What was last read of the field that the preview draws. This includes which model and step it
/// is, a copy of it while a tool is on, whether it has changed since, and any read that is still
/// on its way.
#[derive(Resource, Default)]
pub(super) struct ModelField {
    read: Option<(Entity, FieldAt)>,
    pub(super) copy: Option<FieldCopy>,
    /// Set if the field has changed since it was last read. It is read again once the pipeline
    /// settles.
    stale: bool,
    /// Whether the last read failed. It is only tried again once the field changes.
    failed: bool,
    reading: Option<Reading>,
    /// How many copies have been made. This gives each one its number.
    copies: u64,
}

pub(super) struct FieldCopy {
    pub(super) model: Entity,
    pub(super) field: Arc<SparseField>,
    /// The number of this copy, to distinguish it from the one before.
    pub(super) number: u64,
}

/// The [`Totals`] of the open model.
#[derive(Resource, Default)]
pub struct ModelTotals {
    /// `None` until they have been computed for the first time, and while no model is open.
    pub totals: Option<Totals>,
    /// The model and the step that they are of. This may differ from what is previewed for a
    /// frame after another step is chosen.
    pub of: Option<(Entity, FieldAt)>,
    /// Whether they are being computed again because the field has changed.
    pub updating: bool,
    /// While the section is on, the size of the rectangle around the solid where it is cut.
    pub section: Option<Vec2>,
}

impl ModelField {
    /// Continues a read that is on its way, if there is one. Once it has arrived, returns the
    /// field's totals, and keeps a copy of the field if `keep` is set.
    fn advance(&mut self, model: Entity, keep: bool, device: &RenderDevice) -> Option<Totals> {
        match self.reading.take()?.advance(device) {
            Err(reading) => self.reading = Some(reading),
            Ok(Err(error)) => self.fail(&error),
            Ok(Ok((field, totals))) => {
                self.copies += 1;
                self.copy = keep.then_some(FieldCopy {
                    model,
                    field,
                    number: self.copies,
                });
                return Some(totals);
            }
        }
        None
    }

    fn fail(&mut self, error: &ReadbackError) {
        error!("Cannot read the model's field back to measure it: {error}");
        self.failed = true;
    }
}

/// Reads back the field that the preview draws, when it has changed and the pipeline has
/// settled. Its [`Totals`] are computed from it. While a tool or the section is on, a copy is
/// also kept in [`ModelField`].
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
    // The field changes when a run finishes, or when another step is previewed.
    if !changed.is_empty() {
        field.stale = true;
        field.failed = false;
    }
    // The tools need the copy, and so does the section for the size of the cut.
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
    // If another model or step is shown, read it right away and drop any read of the last one.
    if field.read != Some((model, at)) {
        *field = ModelField::default();
        *totals = ModelTotals::default();
    }
    if let Some(found) = field.advance(model, keep, &device) {
        totals.totals = Some(found);
        totals.of = field.read;
    }

    let settled = status.is_none_or(PipelineStatus::is_settled);
    // Wait until the pipeline has settled. Before that, a field may be incomplete or about to be
    // replaced.
    let wanted = settled && (field.read.is_none() || field.stale || (keep && field.copy.is_none()));
    if wanted
        && field.reading.is_none()
        && !field.failed
        && let Some(pending) = sdf.start_read_back_at(at, &device, &queue)
    {
        field.reading = Some(Reading::new(pending));
        field.read = Some((model, at));
        // Any change from now on comes after this read.
        field.stale = false;
    }
    totals.updating = field.reading.is_some();
}

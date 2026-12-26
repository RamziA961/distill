//! How big the open object's result is, for what is worked out from it, such as what a
//! ready-made step's values start at.
//!
//! It is measured only when asked for, and what is measured is kept with the change to the
//! steps it came after. So there is the size of the result as it now stands or there is
//! none: never one from before the last change, or of a step being previewed.

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::{FieldAt, PipelineStatus, PipelineStep, SdfData};
use distill_core::Aabb;

use super::{History, OpenObject};
use crate::{command::CommandError, measure::Reading};

/// What a step added now would start on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    /// The box around the model, or the work box while there is nothing in it.
    pub bounds: Aabb,
    pub is_empty: bool,
}

/// A model, and how many changes its steps had been through.
type Version = (Entity, u64);

/// The size of the result as last measured, and a measurement on its way.
#[derive(Resource, Default)]
pub struct ResultSize {
    /// Whether it was asked for since the last frame ended, and not there.
    asked: bool,
    /// What the model was when the last frame ended.
    last: Option<Version>,
    /// The box around the solid, `None` when there is no solid, or why it is not known.
    measured: Option<(Version, Result<Option<Aabb>, String>)>,
    reading: Option<(Version, Reading)>,
}

/// Asks how big the result is.
#[derive(SystemParam)]
pub struct ModelSize<'w> {
    result: ResMut<'w, ResultSize>,
    history: Res<'w, History>,
}

impl ModelSize<'_> {
    /// How far the result of `object`, whose steps are `steps`, reaches. Refused as not ready while it is not known, which has it
    /// measured: ask again each frame until it is.
    pub fn of(
        &mut self,
        object: &OpenObject,
        steps: &[PipelineStep],
    ) -> Result<Extent, CommandError> {
        let work_box = object.box_size().map(|side| {
            let half = Vec3::splat(side / 2.0);
            Extent {
                bounds: Aabb::new(-half, half),
                is_empty: true,
            }
        });
        if let Some(work_box) = work_box
            && steps.iter().all(|step| !step.enabled)
        {
            return Ok(work_box);
        }
        let version = (object.model, self.history.version());
        match &self.result.measured {
            Some((of, size)) if *of == version => match size {
                Ok(Some(bounds)) => Ok(Extent {
                    bounds: *bounds,
                    is_empty: false,
                }),
                Ok(None) => work_box.ok_or_else(|| {
                    CommandError::new("The steps leave nothing of the model to add that to.")
                }),
                Err(error) => Err(CommandError::new(format!(
                    "The model could not be measured: {error}"
                ))),
            },
            _ => {
                self.result.asked = true;
                Err(CommandError::not_ready(
                    "The model is still being measured. Try again once its steps have run.",
                ))
            }
        }
    }
}

/// Measures the result if it was asked for, once the steps have run. At the end of a frame,
/// after every change made in it is noted.
pub(super) fn measure_result(
    object: Option<Res<OpenObject>>,
    history: Res<History>,
    models: Query<(&SdfData, &PipelineStatus)>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut size: ResMut<ResultSize>,
) {
    let size = size.as_mut();
    let asked = std::mem::take(&mut size.asked);
    let now = object.map(|object| (object.model, history.version()));
    let before = std::mem::replace(&mut size.last, now);
    if let Some((of, reading)) = size.reading.take() {
        match reading.advance(&device) {
            Ok(read) => {
                let bounds = read.map(|(_, totals)| totals.bounds);
                size.measured = Some((of, bounds.map_err(|error| error.to_string())));
            }
            Err(reading) => size.reading = Some((of, reading)),
        }
    }

    let Some(version) = now else {
        return;
    };
    let is_now = |of: Option<Version>| of == Some(version);
    let found = is_now(size.measured.as_ref().map(|(of, _)| *of))
        || is_now(size.reading.as_ref().map(|(of, _)| *of));
    // The pipeline sees a change the frame after it is made, and until then still says that it
    // has settled.
    if !asked || found || !is_now(before) {
        return;
    }
    if let Ok((sdf, status)) = models.get(version.0)
        && status.is_settled()
        && let Some(pending) = sdf.start_read_back_at(FieldAt::Result, &device, &queue)
    {
        size.reading = Some((version, Reading::new(pending)));
    }
}

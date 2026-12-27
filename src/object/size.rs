//! The size of the open object's result, for what depends on it, such as the initial values of a
//! ready-made step.
//!
//! It is only measured when something asks for it. The measurement is stored together with the
//! change to the steps that it came after. There is therefore either the size of the current
//! result or none at all. It is never the size from before the last change, or that of a step
//! that is being previewed.

use bevy::{
    ecs::system::SystemParam,
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::{FieldAt, PipelineStatus, PipelineStep, SdfData};
use distill_core::Aabb;

use super::{History, OpenObject};
use crate::{command::CommandError, measure::Reading};

/// The model that a step added now would start from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    /// The box around the model, or the work box while the model is empty.
    pub bounds: Aabb,
    pub is_empty: bool,
}

/// A model, and how many times its steps had changed.
type Version = (Entity, u64);

/// The last measured size of the result, and any measurement that is on its way.
#[derive(Resource, Default)]
pub struct ResultSize {
    /// Whether the size was asked for since the end of the last frame, but was not available.
    asked: bool,
    /// The state of the model at the end of the last frame.
    last: Option<Version>,
    /// The box around the solid, or why it is not known. The box is `None` if there is no solid.
    measured: Option<(Version, Result<Option<Aabb>, String>)>,
    reading: Option<(Version, Reading)>,
}

/// Gives access to the size of the result.
#[derive(SystemParam)]
pub struct ModelSize<'w> {
    result: ResMut<'w, ResultSize>,
    history: Res<'w, History>,
}

impl ModelSize<'_> {
    /// The extent of the result of `object`, whose steps are `steps`. If it is not known yet,
    /// this fails as not ready, and starts a measurement. Ask again in each frame until it
    /// succeeds.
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

/// Measures the result if something asked for its size, once the steps have run. This runs at
/// the end of a frame, after all changes in the frame have been recorded.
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
    // The pipeline only notices a change in the frame after it was made. Until then, it still
    // says that it has settled.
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

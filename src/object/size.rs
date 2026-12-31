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
use distill_bevy::{FieldAt, Pipeline, PipelineStatus, PipelineStep, SdfData, SdfPipeline};
use distill_core::{Aabb, ModelUnit, object::SourceFile};
use distill_protocol::Side;

use super::{History, OpenObject, refuse_broken};
use crate::{error::UserError, lengths, measure::Reading};

/// The model that a step added now would start from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    /// The box around the model, or the work box while the model is empty.
    pub bounds: Aabb,
    pub is_empty: bool,
    /// How long a model unit is, if the model has a size.
    pub model_unit: Option<ModelUnit>,
}

/// A model, how many times its steps had changed, and how long its units were. The last one
/// matters because steps can use lengths in real units.
type Version = (Entity, u64, Option<ModelUnit>);

/// The version of the result of `object` now.
fn version(object: &OpenObject, history: &History) -> Version {
    (object.model, history.version(), object.model_unit)
}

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
pub struct ModelSize<'w, 's> {
    result: ResMut<'w, ResultSize>,
    history: Res<'w, History>,
    statuses: Query<'w, 's, &'static PipelineStatus>,
}

impl ModelSize<'_, '_> {
    /// The extent of the result of `object`, whose steps are `steps`, or its work box while the
    /// result is empty. This fails as not ready in the same way as [`Self::solid`].
    pub fn of(&mut self, object: &OpenObject, steps: &[PipelineStep]) -> Result<Extent, UserError> {
        if let Some(bounds) = self.solid(object, steps)? {
            return Ok(Extent {
                bounds,
                is_empty: false,
                model_unit: object.model_unit,
            });
        }
        let side = object.box_size().ok_or_else(|| {
            UserError::new("The steps leave nothing of the model to add that to.")
        })?;
        let half = Vec3::splat(side / 2.0);
        Ok(Extent {
            bounds: Aabb::new(-half, half),
            is_empty: true,
            model_unit: object.model_unit,
        })
    }

    /// The sides of the box around the result of `object`, whose steps are `steps`, in model
    /// units. This fails if the result is empty, and as not ready in the same way as
    /// [`Self::solid`].
    pub fn sides(
        &mut self,
        object: &OpenObject,
        steps: &[PipelineStep],
    ) -> Result<Vec3, UserError> {
        let bounds = self.solid(object, steps)?.ok_or_else(|| {
            UserError::new(
                "The model is empty, so it has no size. Add a step that makes a shape, or \
                 switch off the one that removes it.",
            )
        })?;
        Ok(bounds.extent())
    }

    /// The sides that a size is set for. They are those of the result, or of the mesh itself if
    /// the steps leave nothing of it. A length in a real unit can be the reason that nothing is
    /// left, because it is much longer in the model until there is a size.
    pub fn sides_to_set(
        &mut self,
        object: &OpenObject,
        steps: &[PipelineStep],
    ) -> Result<Vec3, UserError> {
        match (self.solid(object, steps)?, &object.source) {
            (None, SourceFile::Mesh(mesh)) => {
                let positions = mesh.positions.iter();
                let bounds = positions.fold(Aabb::EMPTY, |bounds, &at| bounds.grow(at));
                Ok(bounds.extent())
            }
            _ => self.sides(object, steps),
        }
    }

    /// The box around the result of `object`, whose steps are `steps`, or `None` if there is no
    /// solid. If it is not known yet, this fails as not ready, and starts a measurement. Ask
    /// again in each frame until it succeeds. While a step is broken, it cannot be known.
    fn solid(
        &mut self,
        object: &OpenObject,
        steps: &[PipelineStep],
    ) -> Result<Option<Aabb>, UserError> {
        if object.box_size().is_some() && steps.iter().all(|step| !step.enabled) {
            return Ok(None);
        }
        let version = version(object, &self.history);
        match &self.result.measured {
            Some((of, solid)) if *of == version => solid.clone().map_err(|error| {
                UserError::new(format!("The model could not be measured: {error}"))
            }),
            _ => {
                if let Ok(status) = self.statuses.get(object.model) {
                    refuse_broken(status, steps)?;
                }
                self.result.asked = true;
                Err(UserError::not_ready(
                    "The model is still being measured. Try again once its steps have run.",
                ))
            }
        }
    }
}

/// How long this `side` of a box with these `sides` is.
pub fn along(sides: Vec3, side: Side) -> f32 {
    match side {
        Side::Longest => sides.max_element(),
        Side::X => sides.x,
        Side::Y => sides.y,
        Side::Z => sides.z,
    }
}

/// Sets how long a model unit is, so that this `side` of the result is `size` of `unit` long.
/// Without `size`, the model has none. This fails as not ready until the result has been
/// measured.
pub fn set_size(
    In((size, unit, side)): In<(Option<f32>, distill_protocol::LengthUnit, Side)>,
    object: Option<ResMut<OpenObject>>,
    pipelines: Res<Assets<Pipeline>>,
    mut targets: Query<&mut SdfPipeline>,
    mut model: ModelSize,
) -> Result<(), UserError> {
    let mut object = object.ok_or_else(|| UserError::new("No object is open."))?;
    let mut unit_for = |size: f32| {
        let pipeline = object
            .pipeline(&pipelines)
            .ok_or_else(|| UserError::not_ready("The pipeline has not loaded yet."))?;
        let sides = model.sides_to_set(&object, &pipeline.steps)?;
        ModelUnit::new(size / along(sides, side), lengths::from_client(unit))
            .map_err(|error| UserError::new(format!("Cannot use this size: {error}")))
    };
    let model_unit = size.map(&mut unit_for).transpose()?;
    if object.model_unit != model_unit {
        object.model_unit = model_unit;
        if let Ok(mut target) = targets.get_mut(object.model) {
            target.model_unit = model_unit;
        }
    }
    Ok(())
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
    let now = object.map(|object| version(&object, &history));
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
    let found = is_now(size.measured.as_ref().map(|(of, _)| *of));
    // There is only one read at a time, even if each frame changes something, as while a value
    // is dragged. The newest result is read once the last read has ended.
    let is_reading = size.reading.is_some();
    // The pipeline only notices a change in the frame after it was made. Until then, it still
    // says that it has settled.
    if !asked || found || is_reading || !is_now(before) {
        return;
    }
    if let Ok((sdf, status)) = models.get(version.0)
        && status.is_settled()
        && status.broken().next().is_none()
        && let Some(pending) = sdf.start_read_back_at(FieldAt::Result, &device, &queue)
    {
        size.reading = Some((version, Reading::new(pending)));
    }
}

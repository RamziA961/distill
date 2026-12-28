//! What an app can tell the user while a model is not up to date yet: which kind of work is going
//! on. This is not stored anywhere. It follows from what the entity is waiting for, so it is always
//! about the work that is really left.

use std::sync::Arc;

use bevy::{ecs::system::SystemParam, prelude::*};

use super::{
    forecast::Forecast, job::PendingRun, rough::RoughLook, status::PipelineStatus, wanted::StepSet,
};
use crate::{
    FieldSource, VoxelizedSdf,
    gpu::on_demand::OnDemand,
    steps::{GpuSteps, Purpose, StepProgram},
    voxelization::GpuVoxelizer,
};

/// A kind of work that is done for a model. An app chooses its own words for each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    /// Loading the mesh, and sorting its triangles.
    PreparingMesh,
    /// Compiling shaders. This can take seconds, during which the app goes on drawing.
    Compiling {
        /// The steps whose shaders these are, counted from 0. If there are none, the shaders are
        /// those that every model needs.
        steps: Vec<usize>,
    },
    /// Finding out how much space the result of the steps takes, and how fine its voxels can be.
    FittingGrid,
    /// Turning the mesh into a field.
    Voxelizing,
    /// Running the steps.
    RunningSteps,
    /// Checking what the steps made. They run again if they turn out to need more room.
    Checking,
}

/// The components of a model that say what it is waiting for.
type Waiting = (
    Option<&'static PipelineStatus>,
    Option<&'static FieldSource>,
    Option<&'static RoughLook>,
    Option<&'static Forecast>,
    Option<&'static VoxelizedSdf>,
    Option<&'static PendingRun>,
);

/// Tells which [`Work`] is going on for a model, for a system that shows this to the user.
#[derive(SystemParam)]
pub struct CurrentWork<'w, 's> {
    models: Query<'w, 's, Waiting, With<super::SdfPipeline>>,
    voxelizer: Res<'w, OnDemand<GpuVoxelizer>>,
    steps: Res<'w, OnDemand<Arc<GpuSteps>>>,
}

impl CurrentWork<'_, '_> {
    /// What is being done for `model`, an entity with an [`SdfPipeline`](crate::SdfPipeline).
    /// Returns `None` if there is no such entity, or once it is settled: see
    /// [`PipelineStatus::is_settled`].
    pub fn of(&self, model: Entity) -> Option<Work> {
        let (status, source, look, forecast, voxelized, run) = self.models.get(model).ok()?;
        if status.is_some_and(PipelineStatus::is_settled) {
            return None;
        }
        let Some(source) = source else {
            return Some(Work::PreparingMesh);
        };
        // The jobs below compile these before anything else.
        let (Some(_), Some(steps)) = (self.voxelizer.get(), self.steps.get()) else {
            return Some(Work::Compiling { steps: Vec::new() });
        };
        let fitted_to = look
            .map(|look| &look.steps)
            .or(forecast.map(|forecast| &forecast.steps));
        let voxelized = voxelized.filter(|voxelized| voxelized.is_voxelized());
        Some(
            if let Some(StepSet {
                programs, numbers, ..
            }) = fitted_to
            {
                let programs = numbers.iter().copied().zip(programs.iter());
                compiling(steps, programs, Purpose::Corners).unwrap_or(Work::FittingGrid)
            } else if voxelized.is_none() {
                match source {
                    FieldSource::Mesh(_) => Work::Voxelizing,
                    // There is no mesh, only an empty field to make on the new grid.
                    FieldSource::Blank(_) => Work::FittingGrid,
                }
            } else if let Some(run) = run {
                let programs = run.passes.iter().map(|pass| (pass.step, &pass.program));
                compiling(steps, programs, Purpose::Run).unwrap_or(Work::RunningSteps)
            } else {
                Work::Checking
            },
        )
    }
}

/// The work of compiling those of `programs` that are not built for `purpose` yet, if there are any.
/// Each comes with the number of its step.
fn compiling<'a>(
    steps: &GpuSteps,
    programs: impl Iterator<Item = (usize, &'a Arc<StepProgram>)>,
    purpose: Purpose,
) -> Option<Work> {
    let steps: Vec<usize> = programs
        .filter(|(_, program)| !steps.is_built(program, purpose))
        .map(|(step, _)| step)
        .collect();
    (!steps.is_empty()).then_some(Work::Compiling { steps })
}

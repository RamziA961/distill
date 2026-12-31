//! Pipelines: steps that run one after another on each voxelized mesh, and produce its
//! [`crate::SdfData`]. Each step is a script with its values. After a change, every step runs
//! again, starting from the voxelized mesh. Only the result and the output of the previewed step
//! are kept.

use bevy::prelude::*;
use distill_core::ModelUnit;

mod assets;
mod bands;
mod corners;
mod counts;
mod fields;
mod fitting;
mod forecast;
mod job;
mod outputs;
mod reads;
mod rough;
mod run;
mod status;
mod wanted;
mod work;

pub use assets::{Pipeline, PipelineStep, StepKind};
pub(crate) use fitting::Fitting;
pub use status::{PipelineStatus, StepError};
pub use work::{CurrentWork, Work};

/// Gives every voxelized mesh its [`crate::SdfData`]. This is the result of its [`SdfPipeline`],
/// or the voxelized mesh itself if it has none. A pipeline runs again whenever it or its scripts
/// change. Needs [`crate::script::ScriptPlugin`].
pub struct PipelinePlugin;

impl Plugin for PipelinePlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<Pipeline>().add_plugins((
            run::RunPlugin,
            fitting::FittingPlugin,
            rough::RoughPlugin,
            forecast::ForecastPlugin,
        ));
    }
}

/// The steps to run on a model. Add this to an entity with a
/// [`VoxelizeTargetMarker`](crate::VoxelizeTargetMarker), and its [`SdfData`](crate::SdfData)
/// becomes the result of the steps. Without it, that is just the mesh as a field.
///
/// The steps run again whenever the pipeline, one of its scripts or a value changes. The
/// [`PipelineStatus`] says how far that is.
#[derive(Component, Clone, Debug)]
#[require(
    crate::GridRoom,
    reads::StepReads,
    fitting::Fitting,
    crate::steps::StepPrograms,
    wanted::LastWorking
)]
pub struct SdfPipeline {
    /// The steps to run.
    pub pipeline: Handle<Pipeline>,
    /// The step whose output the preview draws, counted from 0. If this is `None` or past the
    /// end, it is the last step. Export always uses the output of the last step.
    pub preview: Option<usize>,
    /// How long a model unit is, if the model has a size. When it changes, the steps run again
    /// if any of their scripts uses lengths in real units, such as `mm`.
    pub model_unit: Option<ModelUnit>,
}

impl SdfPipeline {
    /// Runs the steps of `pipeline`, and shows the result.
    pub fn new(pipeline: Handle<Pipeline>) -> Self {
        Self {
            pipeline,
            preview: None,
            model_unit: None,
        }
    }
}

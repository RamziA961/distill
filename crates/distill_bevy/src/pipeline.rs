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

pub use assets::{Pipeline, PipelineStep, StepKind};
pub(crate) use fitting::Fitting;
pub use status::{PipelineStatus, StepError};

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

/// Runs a pipeline on an entity's SDF. The entity also needs a [`crate::VoxelizeTargetMarker`].
/// Without this component, the SDF is the voxelized mesh.
///
/// The grid leaves room around the mesh for the steps, as its [`crate::GridRoom`] says. A rough
/// look finds how far the result reaches, and this sets the room. If the result of a run then
/// comes close to a side, that side gets more. Each field holds exact values as far from its
/// surface as the next step was measured to read.
#[derive(Component, Clone, Debug)]
#[require(
    crate::GridRoom,
    reads::StepReads,
    fitting::Fitting,
    crate::steps::StepPrograms
)]
pub struct SdfPipeline {
    pub pipeline: Handle<Pipeline>,
    /// The step whose output the preview draws, counted from 0. If this is `None` or past the
    /// end, it is the last step. Export always uses the output of the last step.
    pub preview: Option<usize>,
    /// How long a model unit is, if the model has a size. When it changes, the steps run again
    /// if any of their scripts uses lengths in real units, such as `mm`.
    pub model_unit: Option<ModelUnit>,
}

impl SdfPipeline {
    pub fn new(pipeline: Handle<Pipeline>) -> Self {
        Self {
            pipeline,
            preview: None,
            model_unit: None,
        }
    }
}

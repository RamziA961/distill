//! Pipelines: steps run one after another on each voxelized mesh, giving its
//! [`crate::SdfData`]. Each step is a script with its values. A change reruns every step
//! from the voxelized mesh, keeping only the result and the previewed step's output.

use bevy::prelude::*;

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

pub use assets::{
    Operation, PIPELINE_EXTENSION, Pipeline, PipelineStep, StepKind, StepScript, step_label,
};
pub(crate) use fitting::Fitting;
pub use status::{PipelineStatus, StepError};

/// Gives every voxelized mesh its [`crate::SdfData`]: the result of its [`SdfPipeline`], or
/// the voxelized mesh itself without one. Loads pipelines from `.pipeline.ron` files and
/// reruns them whenever they or their scripts change. Needs [`crate::ScriptPlugin`].
pub struct PipelinePlugin;

impl Plugin for PipelinePlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<Pipeline>()
            .register_asset_loader(assets::PipelineLoader)
            .add_plugins((
                run::RunPlugin,
                fitting::FittingPlugin,
                rough::RoughPlugin,
                forecast::ForecastPlugin,
            ));
    }
}

/// Runs a pipeline on an entity's SDF. The entity also needs a
/// [`crate::VoxelizeTargetMarker`]. Without this component the SDF is the voxelized mesh.
///
/// Its grid leaves room around the mesh for the steps, as its [`crate::GridRoom`] says: as
/// far as a rough look finds their result reaches, and more on any side a run's result
/// comes close to. Each field holds exact values as far from its surface as the step after
/// it is measured to read.
#[derive(Component, Clone, Debug)]
#[require(
    crate::GridRoom,
    reads::StepReads,
    fitting::Fitting,
    crate::steps::StepPrograms
)]
pub struct SdfPipeline {
    pub pipeline: Handle<Pipeline>,
    /// The step whose output the preview draws, counted from 0; the last step's if `None`
    /// or past the end. Export always takes the last step's.
    pub preview: Option<usize>,
}

impl SdfPipeline {
    pub fn new(pipeline: Handle<Pipeline>) -> Self {
        Self {
            pipeline,
            preview: None,
        }
    }
}

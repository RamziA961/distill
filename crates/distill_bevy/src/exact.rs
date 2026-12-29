//! Makes an exact mesh of a finished model, with sharp edges, if all its steps allow that.

use std::sync::Arc;

use bevy::render::renderer::{RenderDevice, RenderQueue};
use distill_core::{SdfGrid, SparseField, TriangleMesh};
use distill_gpu::{ExactError, ExactSurface, ReadbackError, Script, ScriptValues};

use crate::{FieldSource, SdfData, steps::StepProgram};

/// Why there is no exact mesh of a model. Steps are counted from 0, and those that are switched off
/// count too.
#[derive(Debug, thiserror::Error)]
pub enum NotExact {
    #[error("the model starts from an imported mesh")]
    ImportedMesh,
    /// One of the steps does not allow it. `why` goes on from the name of the step.
    #[error("step {step} {why}")]
    Step { step: usize, why: &'static str },
    #[error(transparent)]
    Joining(#[from] ExactError),
    #[error(transparent)]
    Read(#[from] ReadbackError),
}

/// Makes the exact mesh of a model as it was when [`SdfData::exact_mesher`] returned this. The model
/// can change in the meantime, and the work can be done on any thread.
pub struct ExactMesher {
    steps: Vec<(Arc<Script>, ScriptValues)>,
    grid: SdfGrid,
    /// The distance that the first step gets everywhere.
    blank: f32,
    device: RenderDevice,
    queue: RenderQueue,
}

impl SdfData {
    /// What makes the exact mesh of this model, which starts from `source`. If one of the steps
    /// prevents that, this says which.
    pub fn exact_mesher(
        &self,
        source: &FieldSource,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Result<ExactMesher, NotExact> {
        let FieldSource::Blank(work_box) = source else {
            return Err(NotExact::ImportedMesh);
        };
        let mut numbers = Vec::new();
        let mut steps = Vec::new();
        for (step, recipe) in self.recipe.iter().enumerate() {
            // A step without a recipe passes its input through.
            let Some((program, _)) = recipe else {
                continue;
            };
            let StepProgram::Script(program) = &**program else {
                return Err(NotExact::Step {
                    step,
                    why: "is built in, and not a script",
                });
            };
            numbers.push(step);
            steps.push((program.script().clone(), program.values().clone()));
        }
        ExactSurface::check(&borrowed(&steps)).map_err(|error| match error {
            ExactError::TooManyReads { step } => NotExact::Step {
                step: numbers[step],
                why: "reads the model at too many points",
            },
            error => error.into(),
        })?;
        Ok(ExactMesher {
            steps,
            grid: self.grid,
            blank: work_box.blank_distance(),
            device: device.clone(),
            queue: queue.clone(),
        })
    }
}

impl ExactMesher {
    /// Makes the mesh. `field` is the model's result, read back from the GPU.
    ///
    /// This compiles shaders and waits for the GPU, so do not run it on the thread that draws. To
    /// stop it, drop it.
    pub async fn mesh(&self, field: &SparseField) -> Result<TriangleMesh, NotExact> {
        let device = self.device.wgpu_device();
        let steps = borrowed(&self.steps);
        let surface = ExactSurface::new(device, &steps, &self.grid, self.blank).await?;
        Ok(surface.mesh(device, &self.queue, field).await?)
    }
}

fn borrowed(steps: &[(Arc<Script>, ScriptValues)]) -> Vec<(&Script, &ScriptValues)> {
    (steps.iter())
        .map(|(script, values)| (&**script, values))
        .collect()
}

//! Gets the exact surface of a finished model, and a mesh of it with sharp edges, if all its steps
//! allow that.

use std::sync::Arc;

use bevy::render::renderer::{RenderDevice, RenderQueue};
use distill_core::{SdfGrid, SparseField, TriangleMesh};
use distill_gpu::{ExactSurface, ReadbackError, ScriptBuildError};
use distill_script::{Script, ScriptValues};

use crate::{FieldSource, SdfData, steps::StepProgram};

/// Why there is no exact surface of a model. Steps are counted from 0, and those that are switched off
/// count too.
#[derive(Debug, thiserror::Error)]
pub enum NotExact {
    #[error("the model starts from an imported mesh")]
    ImportedMesh,
    /// One of the steps does not allow it. `why` goes on from the name of the step.
    #[error("step {step} {why}")]
    Step { step: usize, why: &'static str },
    #[error(transparent)]
    NotBuilt(#[from] ScriptBuildError),
    #[error(transparent)]
    Read(#[from] ReadbackError),
}

/// Knows the exact surface of a model, and makes a mesh of it. Both are as they were when
/// [`SdfData::exact_mesher`] returned this. The model can change in the meantime, and the work can be
/// done on any thread.
pub struct ExactMesher {
    steps: Vec<(Arc<Script>, ScriptValues)>,
    grid: SdfGrid,
    /// The distance that the first step gets everywhere.
    blank: f32,
    device: RenderDevice,
    queue: RenderQueue,
}

impl SdfData {
    /// What knows the exact surface of this model, which starts from `source`. If one of the steps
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
            steps.push((program.script().clone(), program.values().clone()));
        }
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
        Ok(self.surface().await?.mesh(field).await?)
    }

    /// The exact surface, to ask for more than its mesh. This compiles shaders, and using it waits
    /// for the GPU, as in [`Self::mesh`].
    pub async fn surface(&self) -> Result<ExactSurface, NotExact> {
        let device = self.device.wgpu_device();
        let steps: Vec<_> = (self.steps.iter())
            .map(|(script, values)| (&**script, values))
            .collect();
        Ok(ExactSurface::new(device, &self.queue, &steps, &self.grid, self.blank).await?)
    }
}

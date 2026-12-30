//! Makes an exact mesh of a finished model, with sharp edges, if its steps allow that.

use std::sync::Arc;

use bevy::render::renderer::{RenderDevice, RenderQueue};
use distill_core::{SdfGrid, SparseField, TriangleMesh};
use distill_gpu::{ExactError, ExactStart, ExactSurface, ReadbackError, Script, ScriptValues};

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
    /// The steps that are exact. Those before them are in `start`.
    steps: Vec<(Arc<Script>, ScriptValues)>,
    start: ExactStart,
    grid: SdfGrid,
    device: RenderDevice,
    queue: RenderQueue,
}

impl SdfData {
    /// What makes the exact mesh of this model, which starts from `source`. If one of the steps
    /// prevents that, this says which.
    ///
    /// If a step reads its input at many points, only the last steps are exact, and start from the
    /// stored output of the step before them. That output is computed again for this, and the work
    /// is submitted to `queue`.
    ///
    /// # Panics
    ///
    /// May panic if the model has not been computed: see [`Self::is_computed`].
    pub fn exact_mesher(
        &self,
        source: &FieldSource,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Result<ExactMesher, NotExact> {
        let FieldSource::Blank(work_box) = source else {
            return Err(NotExact::ImportedMesh);
        };
        let mut scripts = Vec::new();
        let mut last_built_in = None;
        for (step, recipe) in self.recipe.iter().enumerate() {
            // A step without a recipe passes its input through.
            match recipe.as_ref().map(|(program, _)| &**program) {
                None => {}
                Some(StepProgram::Script(program)) => scripts.push((step, program)),
                Some(_) => last_built_in = Some(step),
            }
        }
        let all: Vec<&Script> = scripts
            .iter()
            .map(|(_, program)| &**program.script())
            .collect();
        let exact = scripts.split_off(ExactSurface::first_step(&all));
        // The steps before the first exact one, if any of those is a script.
        let before = if scripts.is_empty() {
            0..0
        } else {
            0..exact[0].0
        };
        if let Some(step) = last_built_in.filter(|step| !before.contains(step)) {
            return Err(NotExact::Step {
                step,
                why: "is built in, and not a script",
            });
        }
        if exact.is_empty() {
            return Err(ExactError::NoSteps.into());
        }
        let start = match before.last() {
            None => ExactStart::Blank(work_box.blank_distance()),
            Some(step) => {
                let stored = self.compute_again(step, device, queue);
                ExactStart::Stored(stored.expect("the steps have run"))
            }
        };
        let steps = (exact.iter())
            .map(|(_, program)| (program.script().clone(), program.values().clone()))
            .collect();
        Ok(ExactMesher {
            steps,
            start,
            grid: self.grid,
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
        let steps: Vec<_> = (self.steps.iter())
            .map(|(script, values)| (&**script, values))
            .collect();
        let surface = ExactSurface::new(device, &steps, &self.grid, &self.start).await?;
        Ok(surface.mesh(device, &self.queue, field).await?)
    }
}

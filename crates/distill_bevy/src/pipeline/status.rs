//! How an entity's pipeline is doing: whether it has settled, and why a step could not run.

use bevy::prelude::*;
use distill_gpu::ScriptError;

use super::wanted::{StepPlan, Wanted};

/// Why a step, or the whole pipeline, could not run. A step that cannot run is skipped: the next
/// one gets what the one before it wrote.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum StepError {
    /// The pipeline could not be loaded. The log says why.
    #[error("the pipeline could not be loaded; see the log")]
    PipelineNotLoaded,
    /// The script could not be loaded. The log says why.
    #[error("the script could not be loaded; see the log")]
    ScriptNotLoaded,
    /// No version of the script compiles. The compile error is in [`crate::Scripts`].
    #[error("no version of the script compiles")]
    NoVersionCompiles,
    /// The script has a mistake, or a value does not suit it.
    #[error(transparent)]
    Script(#[from] ScriptError),
    /// The passes that run steps could not be built on this GPU. The error is in the log.
    #[error("no step can run on this GPU; see the log")]
    Unavailable,
}

/// How the pipeline of an entity is doing: whether its result is up to date, and what went wrong.
/// The app shows this beside the steps, and an export waits until it is settled.
#[derive(Component, Debug, Default)]
pub struct PipelineStatus {
    /// Why the pipeline itself could not run, if that is the case.
    error: Option<StepError>,
    /// Why each step could not run, by step.
    steps: Vec<Option<StepError>>,
    /// Whether the surface of each step still reached past its bricks after all rounds, by step,
    /// according to the counts of the latest run. This is empty until the counts are back.
    leaked: Vec<bool>,
    /// Whether the SDF is what the pipeline now asks for; see [`Self::is_settled`].
    settled: bool,
}

impl PipelineStatus {
    /// Why the pipeline could not run at all, if that is the case. The SDF is then the voxelized
    /// mesh.
    pub fn error(&self) -> Option<&StepError> {
        self.error.as_ref()
    }

    /// Why the step number `step` could not run with its values, if that is the case. It then
    /// passes its input through. Compile errors are in [`crate::Scripts`]: if a script does not
    /// compile, its last version that did keeps running.
    pub fn step_error(&self, step: usize) -> Option<&StepError> {
        self.steps.get(step)?.as_ref()
    }

    /// Whether the surface of the step number `step` still reached past its bricks after the
    /// rounds that give it more. This is about the latest run whose counts are back. The output
    /// is interpolated from the corners of its cells there, so where the surface has detail
    /// finer than a cell, it may have holes or be in the wrong place.
    pub fn leaked(&self, step: usize) -> bool {
        self.leaked.get(step).copied().unwrap_or(false)
    }

    /// Whether the SDF is what the pipeline now asks for. For this, the mesh must be voxelized,
    /// the current text of every enabled step's script must have compiled or failed to, and the
    /// last run that was asked for must be done. If the pipeline, a script or a value changes,
    /// this is false until the new run is done, one or more frames later.
    pub fn is_settled(&self) -> bool {
        self.settled
    }

    /// Stores why the pipeline, or any step of `wanted`, cannot run. `wanted` is about to run.
    pub(super) fn start(&mut self, wanted: Wanted) {
        self.error = wanted.error;
        self.steps = wanted
            .steps
            .into_iter()
            .map(|(_, plan)| match plan {
                StepPlan::Pass(error) => error,
                StepPlan::Run(_) => None,
            })
            .collect();
        self.leaked.clear();
    }

    /// Stores why the GPU refused the step number `step`.
    pub(super) fn refuse(&mut self, step: usize, error: ScriptError) {
        if let Some(slot) = self.steps.get_mut(step) {
            *slot = Some(error.into());
        }
    }
}

/// Sets whether `status` is settled. This is called every frame, so it only marks the status as
/// changed if the value changes.
pub(super) fn settle(status: &mut Mut<PipelineStatus>, settled: bool) {
    if status.settled != settled {
        status.settled = settled;
    }
}

/// Stores why the pipeline, or any step of `wanted`, cannot run, in cases where this changes but
/// nothing has to run again. For example, a step that cannot run may be switched off, and it
/// passes its input through either way. For steps that do run, the last error from the GPU is
/// kept.
pub(super) fn explain(status: &mut Mut<PipelineStatus>, wanted: Wanted) {
    if status.error != wanted.error {
        status.error = wanted.error;
    }
    for (step, (_, plan)) in wanted.steps.into_iter().enumerate() {
        if let StepPlan::Pass(error) = plan
            && status.steps.get(step).is_some_and(|known| *known != error)
        {
            status.steps[step] = error;
        }
    }
}

/// Sets which steps leaked past their bricks. Only marks `status` as changed if this changes.
pub(super) fn set_leaked(status: &mut Mut<PipelineStatus>, leaking: impl Iterator<Item = usize>) {
    let mut leaked = vec![false; status.steps.len()];
    for step in leaking {
        if let Some(slot) = leaked.get_mut(step) {
            *slot = true;
        }
    }
    if status.leaked != leaked {
        status.leaked = leaked;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settling_as_before_leaves_the_status_unchanged() {
        let mut world = World::new();
        let entity = world.spawn(PipelineStatus::default()).id();
        let settle_it = world.register_system(|mut statuses: Query<&mut PipelineStatus>| {
            settle(&mut statuses.single_mut().unwrap(), true);
        });
        // Whether the status has changed since this system last ran.
        let changed = world
            .register_system(|statuses: Query<(), Changed<PipelineStatus>>| !statuses.is_empty());
        world.run_system(settle_it).unwrap();
        assert!(world.run_system(changed).unwrap());
        // Every frame asks for this again, which must not mark it as changed.
        world.run_system(settle_it).unwrap();
        assert!(!world.run_system(changed).unwrap());
        assert!(world.get::<PipelineStatus>(entity).unwrap().is_settled());
    }
}

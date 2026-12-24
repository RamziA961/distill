//! How an entity's pipeline went: whether it has settled, and why a step could not run.

use bevy::prelude::*;
use distill_gpu::ScriptError;

use super::wanted::{StepPlan, Wanted};

/// Why a step, or the pipeline, could not run. A step that cannot run passes its input
/// through.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum StepError {
    #[error("the pipeline could not be loaded; see the log")]
    PipelineNotLoaded,
    #[error("the script could not be loaded; see the log")]
    ScriptNotLoaded,
    /// The script's compile error is in [`crate::Scripts`].
    #[error("no version of the script compiles")]
    NoVersionCompiles,
    #[error(transparent)]
    Script(#[from] ScriptError),
    /// What runs steps could not be built on this GPU; the error is in the log.
    #[error("no step can run on this GPU; see the log")]
    Unavailable,
}

/// How an entity's pipeline went.
#[derive(Component, Debug, Default)]
pub struct PipelineStatus {
    /// Why the pipeline itself could not run, if it could not.
    error: Option<StepError>,
    /// Why each step could not run, by step.
    steps: Vec<Option<StepError>>,
    /// Whether each step's surface still reached past its bricks after its rounds, by
    /// step, as the latest run's counts found; empty until they are back.
    leaked: Vec<bool>,
    /// Whether the SDF is what the pipeline now asks for; see [`Self::is_settled`].
    settled: bool,
}

impl PipelineStatus {
    /// Why the pipeline could not run at all, if it could not. The SDF is then the
    /// voxelized mesh.
    pub fn error(&self) -> Option<&StepError> {
        self.error.as_ref()
    }

    /// Why step `step` could not run with its values, if it could not; it passes its input
    /// through. Compile errors are in [`crate::Scripts`]: a script that does not compile
    /// keeps running its last version that did.
    pub fn step_error(&self, step: usize) -> Option<&StepError> {
        self.steps.get(step)?.as_ref()
    }

    /// Whether step `step`'s surface still reached past its bricks after the rounds that
    /// give it more, in the latest run whose counts are back. Its output's values there
    /// are its cells' corners interpolated, so the surface may have holes or sit off where
    /// it is finer than a cell.
    pub fn leaked(&self, step: usize) -> bool {
        self.leaked.get(step).copied().unwrap_or(false)
    }

    /// Whether the SDF is what the pipeline now asks for: the mesh is voxelized, every
    /// enabled step's script has compiled its current text (or failed to), and the last
    /// run asked for is done. A change to the pipeline, a script or a value unsettles it
    /// until its run is done, a frame or more later.
    pub fn is_settled(&self) -> bool {
        self.settled
    }

    /// Takes why the pipeline or any step of `wanted`, which is about to run, cannot.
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

    /// Takes why the GPU refused step `step`.
    pub(super) fn refuse(&mut self, step: usize, error: ScriptError) {
        if let Some(slot) = self.steps.get_mut(step) {
            *slot = Some(error.into());
        }
    }
}

/// Sets whether `status` is settled, marking it changed only if that changes, as it is
/// asked every frame.
pub(super) fn settle(status: &mut Mut<PipelineStatus>, settled: bool) {
    if status.settled != settled {
        status.settled = settled;
    }
}

/// Takes why the pipeline or any step of `wanted` cannot run where that changes without
/// anything to run again, as when a step that cannot run is switched off: both pass their
/// input through. What a step that runs last heard from the GPU stays.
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

/// Sets which steps leaked past their bricks, marking `status` changed only if that changes.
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
        // Whether the status changed since this last ran.
        let changed = world
            .register_system(|statuses: Query<(), Changed<PipelineStatus>>| !statuses.is_empty());
        world.run_system(settle_it).unwrap();
        assert!(world.run_system(changed).unwrap());
        // Settled again, as every frame asks, it is not changed.
        world.run_system(settle_it).unwrap();
        assert!(!world.run_system(changed).unwrap());
        assert!(world.get::<PipelineStatus>(entity).unwrap().is_settled());
    }
}

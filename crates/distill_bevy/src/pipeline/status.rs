//! How an entity's pipeline is doing: whether it has settled, and which steps are broken.

use bevy::prelude::*;
use distill_gpu::ScriptBuildError;
use distill_script::ScriptError;

/// Why a step, or the whole pipeline, cannot run.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum StepError {
    /// The pipeline could not be loaded. The log says why.
    #[error("the pipeline could not be loaded; see the log")]
    PipelineNotLoaded,
    /// The script could not be loaded. The log says why.
    #[error("the script could not be loaded; see the log")]
    ScriptNotLoaded,
    /// The script does not compile. The compile error is in [`crate::Scripts`].
    #[error("the script does not compile")]
    DoesNotCompile,
    /// A value does not suit the script.
    #[error(transparent)]
    Script(#[from] ScriptError),
    /// The script is right, but could not be built for the GPU.
    #[error(transparent)]
    NotBuilt(#[from] ScriptBuildError),
}

/// What is wrong with an entity's pipeline as it is now.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Problems {
    /// Why the pipeline itself cannot run, if that is the case.
    pub(super) pipeline: Option<StepError>,
    /// Why each step cannot run, by step.
    pub(super) steps: Vec<Option<StepError>>,
    /// Whether an older version of the steps runs because of that.
    pub(super) older: bool,
}

/// How the pipeline of an entity is doing: whether its result is up to date, and what went wrong.
/// The app shows this beside the steps, and an export waits until it is settled.
///
/// If a step is broken, none of the current steps run. The model stays as it was when all steps last
/// worked, so that it is never a mix of old and new steps.
#[derive(Component, Debug, Default)]
pub struct PipelineStatus {
    problems: Problems,
    /// The steps whose surface still reached past their bricks after all rounds, according to the
    /// counts of the latest run. This is empty until the counts are back.
    leaked: Vec<usize>,
    /// Whether the SDF is what the pipeline now asks for; see [`Self::is_settled`].
    settled: bool,
}

impl PipelineStatus {
    /// Why the pipeline could not run at all, if that is the case. The SDF is then the voxelized
    /// mesh.
    pub fn error(&self) -> Option<&StepError> {
        self.problems.pipeline.as_ref()
    }

    /// Why the step number `step` cannot run, if that is the case.
    pub fn step_error(&self, step: usize) -> Option<&StepError> {
        self.problems.steps.get(step)?.as_ref()
    }

    /// The numbers of the steps that are broken, which are those with a [`Self::step_error`]. While
    /// there are any, the model is not what the current steps make.
    pub fn broken(&self) -> impl Iterator<Item = usize> {
        let steps = self.problems.steps.iter().enumerate();
        steps.filter_map(|(step, error)| error.is_some().then_some(step))
    }

    /// Whether the model is what an older version of the steps makes, because a step is broken. If a
    /// step is broken and this is false, the steps have never all worked, and the model is only what
    /// they start from.
    pub fn is_older(&self) -> bool {
        self.problems.older
    }

    /// Whether the surface of the step number `step` still reached past its bricks after the
    /// rounds that give it more. This is about the latest run whose counts are back. The output
    /// is interpolated from the corners of its cells there, so where the surface has detail
    /// finer than a cell, it may have holes or be in the wrong place.
    pub fn leaked(&self, step: usize) -> bool {
        // The steps of an older version may have other numbers.
        !self.is_older() && self.leaked.contains(&step)
    }

    /// Whether the SDF is what the pipeline now asks for. For this, the mesh must be voxelized,
    /// the current text of every enabled step's script must have compiled or failed to, and the
    /// last run that was asked for must be done. If the pipeline, a script or a value changes,
    /// this is false until the new run is done, one or more frames later.
    pub fn is_settled(&self) -> bool {
        self.settled
    }

    /// Forgets what was found about the last run, because another starts.
    pub(super) fn start(&mut self) {
        self.leaked.clear();
    }
}

/// Sets whether `status` is settled. This is called every frame, so it only marks the status as
/// changed if the value changes.
pub(super) fn settle(status: &mut Mut<PipelineStatus>, settled: bool) {
    if status.settled != settled {
        status.settled = settled;
    }
}

/// Stores what is wrong with the pipeline. This can change even if nothing has to run again, for
/// example if another step breaks too. It only marks `status` as changed if it does.
pub(super) fn explain(status: &mut Mut<PipelineStatus>, problems: Problems) {
    if status.problems != problems {
        status.problems = problems;
    }
}

/// Sets which steps leaked past their bricks. Only marks `status` as changed if this changes.
pub(super) fn set_leaked(status: &mut Mut<PipelineStatus>, leaking: impl Iterator<Item = usize>) {
    let leaked: Vec<_> = leaking.collect();
    if status.leaked != leaked {
        status.leaked = leaked;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An older version of the steps can have more of them, and may be what runs once a change is
    /// undone, without running again.
    #[test]
    fn a_leak_in_an_older_version_is_told_once_that_is_current_again() {
        let mut world = World::new();
        let entity = world.spawn(PipelineStatus::default()).id();
        let mut status = world.get_mut::<PipelineStatus>(entity).unwrap();
        let problems = |steps: usize, older| Problems {
            steps: vec![None; steps],
            older,
            ..default()
        };
        explain(&mut status, problems(2, true));
        set_leaked(&mut status, [2].into_iter());
        assert!(!status.leaked(2));
        explain(&mut status, problems(3, false));
        assert!(status.leaked(2));
    }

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

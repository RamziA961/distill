//! What an entity's pipeline should compute now: what each step runs, from the pipeline and
//! its scripts as they are, or why it cannot.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

use bevy::{ecs::system::SystemParam, prelude::*};
use distill_core::object::BuiltIn;
use distill_gpu::ScriptValues;

use super::{Pipeline, PipelineStep, SdfPipeline, StepKind, status::StepError};
use crate::{
    ScriptSource, Scripts,
    steps::{StepProgram, StepPrograms},
};

/// What a step computes, compared to decide whether it must run again.
#[derive(Clone, Debug, PartialEq, Hash)]
pub(super) enum StepKey {
    /// Passes its input through: switched off, or unable to run.
    Pass,
    Script {
        script: AssetId<ScriptSource>,
        revision: u64,
        /// Shared by versions that differ in values alone: see [`distill_gpu::Script::wording`].
        wording: u64,
        /// Those it loads as it runs: others change its revision.
        values: ScriptValues,
    },
    BuiltIn(BuiltIn),
}

/// A number that changes whenever `keys`, what the steps compute, do.
pub(super) fn fingerprint<'a>(keys: impl IntoIterator<Item = &'a StepKey>) -> u64 {
    let mut hasher = DefaultHasher::new();
    for key in keys {
        key.hash(&mut hasher);
    }
    hasher.finish()
}

/// A number that changes whenever which scripts and operations run, and in what order, do,
/// but not with their values.
pub(super) fn scripts_fingerprint<'a>(keys: impl IntoIterator<Item = &'a StepKey>) -> u64 {
    let mut hasher = DefaultHasher::new();
    for key in keys {
        match key {
            StepKey::Pass => {}
            StepKey::Script {
                script, wording, ..
            } => (script, wording).hash(&mut hasher),
            StepKey::BuiltIn(built_in) => built_in.operation().hash(&mut hasher),
        }
    }
    hasher.finish()
}

/// The steps an entity runs, as they were when a look, a forecast or a run of them was asked
/// for.
#[derive(Clone, Debug)]
pub(crate) struct StepSet {
    /// What they compute: see [`Wanted::fingerprint`].
    pub(super) fingerprint: u64,
    /// The scripts and operations they are, whatever their values.
    pub(super) scripts: u64,
    /// The program of each step that runs, in order.
    pub(super) programs: Arc<[Arc<StepProgram>]>,
}

/// What a step does, and why not if it passes its input through.
pub(super) enum StepPlan {
    Pass(Option<StepError>),
    Run(Arc<StepProgram>),
}

impl StepPlan {
    /// What it runs, if it does not pass its input through.
    pub(super) fn program(&self) -> Option<&Arc<StepProgram>> {
        match self {
            Self::Pass(_) => None,
            Self::Run(program) => Some(program),
        }
    }
}

/// What an entity's pipeline should compute now: nothing, without one.
#[derive(Default)]
pub(super) struct Wanted {
    /// Why the pipeline itself cannot run, if it cannot.
    pub(super) error: Option<StepError>,
    /// Each step's key and plan.
    pub(super) steps: Vec<(StepKey, StepPlan)>,
}

impl Wanted {
    /// A number that changes whenever what the steps compute does.
    pub(super) fn fingerprint(&self) -> u64 {
        fingerprint(self.steps.iter().map(|(key, _)| key))
    }

    /// The steps it runs.
    pub(super) fn step_set(&self) -> StepSet {
        StepSet {
            fingerprint: self.fingerprint(),
            scripts: scripts_fingerprint(self.steps.iter().map(|(key, _)| key)),
            programs: self.programs().cloned().collect(),
        }
    }

    /// Each step's key.
    pub(super) fn keys(&self) -> Vec<StepKey> {
        self.steps.iter().map(|(key, _)| key.clone()).collect()
    }

    /// Whether each step runs.
    pub(super) fn running(&self) -> Vec<bool> {
        let runs = |(_, plan): &(StepKey, StepPlan)| plan.program().is_some();
        self.steps.iter().map(runs).collect()
    }

    /// This with no step running, each that would refused for `error`.
    pub(super) fn refused(mut self, error: &StepError) -> Self {
        for (_, plan) in &mut self.steps {
            if plan.program().is_some() {
                *plan = StepPlan::Pass(Some(error.clone()));
            }
        }
        self
    }

    /// The program of each step that runs, in order.
    pub(super) fn programs(&self) -> impl Iterator<Item = &Arc<StepProgram>> {
        self.steps.iter().filter_map(|(_, plan)| plan.program())
    }
}

/// Pipelines and their scripts, as loaded and compiled so far.
#[derive(SystemParam)]
pub(super) struct PipelineAssets<'w> {
    pipelines: Res<'w, Assets<Pipeline>>,
    scripts: Res<'w, Scripts>,
    sources: Res<'w, Assets<ScriptSource>>,
    asset_server: Res<'w, AssetServer>,
}

impl PipelineAssets<'_> {
    /// What `pipeline` should compute now, or `None` while it or a script is still loading.
    /// A step whose script has not changed keeps its pipelines in `programs`, which then hold
    /// those of the steps as they are.
    pub(super) fn wanted(
        &self,
        pipeline: &SdfPipeline,
        programs: &mut StepPrograms,
    ) -> Option<Wanted> {
        let id = pipeline.pipeline.id();
        let Some(pipeline) = self.pipelines.get(id) else {
            let loading = self.asset_server.load_state(id).is_loading();
            return (!loading).then(|| Wanted {
                error: Some(StepError::PipelineNotLoaded),
                ..default()
            });
        };
        let steps = pipeline
            .steps
            .iter()
            .map(|step| self.wanted_step(step, programs))
            .collect::<Option<_>>()?;
        let wanted = Wanted { error: None, steps };
        programs.hold(wanted.programs().cloned());
        Some(wanted)
    }

    /// What `step` should compute now, or `None` while its script is still loading.
    fn wanted_step(
        &self,
        step: &PipelineStep,
        programs: &StepPrograms,
    ) -> Option<(StepKey, StepPlan)> {
        if !step.enabled {
            return Some((StepKey::Pass, StepPlan::Pass(None)));
        }
        match &step.kind {
            StepKind::Script(script) => self.wanted_script(script, programs),
            StepKind::BuiltIn(built_in) => Some((
                StepKey::BuiltIn(built_in.clone()),
                StepPlan::Run(Arc::new(StepProgram::built_in(built_in))),
            )),
        }
    }

    /// What a step running the script `source` should compute now, or `None` while that
    /// is still loading.
    fn wanted_script(
        &self,
        source: &Handle<ScriptSource>,
        programs: &StepPrograms,
    ) -> Option<(StepKey, StepPlan)> {
        let pass = |error| Some((StepKey::Pass, StepPlan::Pass(Some(error))));
        let id = source.id();
        let compiled = self.scripts.get(id);
        let Some((revision, script)) = compiled.and_then(|compiled| compiled.latest()) else {
            return match compiled {
                Some(_) => pass(StepError::NoVersionCompiles),
                // Wait while a version may soon compile: the script is loading, or has
                // loaded and compiles this frame.
                None if self.sources.contains(id)
                    || self.asset_server.load_state(id).is_loading() =>
                {
                    None
                }
                // It failed to load, or was removed.
                None => pass(StepError::ScriptNotLoaded),
            };
        };
        let values = match script.values(&[]) {
            Ok(values) => values,
            Err(error) => return pass(error.into()),
        };
        let key = StepKey::Script {
            script: id,
            revision,
            wording: script.wording(),
            values: values.clone(),
        };
        let program = StepProgram::Script(programs.get(script, values));
        Some((key, StepPlan::Run(Arc::new(program))))
    }

    /// Whether every enabled step's script has compiled its current text, or failed to: a
    /// script edited this frame compiles in a later one, and until then the steps run its
    /// last version.
    pub(super) fn scripts_compiled(&self, pipeline: &SdfPipeline) -> bool {
        let Some(pipeline) = self.pipelines.get(&pipeline.pipeline) else {
            return true;
        };
        pipeline
            .steps
            .iter()
            .filter(|step| step.enabled)
            .filter_map(PipelineStep::script)
            .all(|script| match self.sources.get(script) {
                Some(source) => self
                    .scripts
                    .get(script)
                    .is_some_and(|compiled| compiled.text() == source.text),
                None => !self.asset_server.load_state(script).is_loading(),
            })
    }
}

#[cfg(test)]
mod tests {
    use distill_gpu::Script;

    use super::*;

    #[test]
    fn a_value_compiled_in_leaves_the_scripts_as_they_were() {
        let script = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }";
        let values = Script::compile(script).unwrap().values(&[]).unwrap();
        let key = |revision, wording| {
            [StepKey::Script {
                script: AssetId::default(),
                revision,
                wording,
                values: values.clone(),
            }]
        };
        assert_ne!(fingerprint(&key(1, 7)), fingerprint(&key(2, 7)));
        assert_eq!(
            scripts_fingerprint(&key(1, 7)),
            scripts_fingerprint(&key(2, 7))
        );
        assert_ne!(
            scripts_fingerprint(&key(1, 7)),
            scripts_fingerprint(&key(2, 8))
        );
    }
}

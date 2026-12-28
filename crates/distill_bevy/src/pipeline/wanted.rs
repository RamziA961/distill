//! What an entity's pipeline should compute now. From the current state of the pipeline and its
//! scripts, this works out what each step runs, or why it cannot run.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

use bevy::{ecs::system::SystemParam, prelude::*};
use distill_core::{ModelUnit, object::BuiltIn};
use distill_gpu::ScriptValues;

use super::{Pipeline, PipelineStep, SdfPipeline, StepKind, status::StepError};
use crate::{
    ScriptSource, Scripts,
    steps::{StepProgram, StepPrograms},
};

/// What a step computes. This is compared to decide whether the step has to run again.
#[derive(Clone, Debug, PartialEq, Hash)]
pub(super) enum StepKey {
    /// Passes its input through, because it is switched off or cannot run.
    Pass,
    Script {
        script: AssetId<ScriptSource>,
        revision: u64,
        /// Versions of a script that only differ in their values share this number: see
        /// [`distill_gpu::Script::wording`].
        wording: u64,
        /// The values that the script loads as it runs. If any other value changes, the script
        /// gets a new revision.
        values: ScriptValues,
    },
    BuiltIn(BuiltIn),
}

/// A number that changes whenever `keys`, which say what the steps compute, change.
pub(super) fn fingerprint<'a>(keys: impl IntoIterator<Item = &'a StepKey>) -> u64 {
    let mut hasher = DefaultHasher::new();
    for key in keys {
        key.hash(&mut hasher);
    }
    hasher.finish()
}

/// A number that changes whenever other scripts or operations run, or run in another order. It
/// does not change with their values.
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

/// The steps that an entity runs, as they were when a look, a forecast or a run was asked for.
#[derive(Clone, Debug)]
pub(crate) struct StepSet {
    /// What they compute: see [`Wanted::fingerprint`].
    pub(super) fingerprint: u64,
    /// Which scripts and operations the steps are, whatever their values.
    pub(super) scripts: u64,
    /// The program of each step that runs, in order.
    pub(super) programs: Arc<[Arc<StepProgram>]>,
}

/// What a step does, or why it passes its input through.
pub(super) enum StepPlan {
    Pass(Option<StepError>),
    Run(Arc<StepProgram>),
}

impl StepPlan {
    /// What the step runs, or `None` if it passes its input through.
    pub(super) fn program(&self) -> Option<&Arc<StepProgram>> {
        match self {
            Self::Pass(_) => None,
            Self::Run(program) => Some(program),
        }
    }
}

/// What an entity's pipeline should compute now. Without a pipeline, this is nothing.
#[derive(Default)]
pub(super) struct Wanted {
    /// Why the pipeline itself cannot run, if that is the case.
    pub(super) error: Option<StepError>,
    /// Each step's key and plan.
    pub(super) steps: Vec<(StepKey, StepPlan)>,
}

impl Wanted {
    /// A number that changes whenever what the steps compute changes.
    pub(super) fn fingerprint(&self) -> u64 {
        fingerprint(self.steps.iter().map(|(key, _)| key))
    }

    /// The steps that run.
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

    /// The same, but with no step running. Each step that would have run gives `error` as the
    /// reason.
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

/// The pipelines and scripts that have been loaded and compiled so far.
#[derive(SystemParam)]
pub(super) struct PipelineAssets<'w> {
    pipelines: Res<'w, Assets<Pipeline>>,
    scripts: Res<'w, Scripts>,
    sources: Res<'w, Assets<ScriptSource>>,
    asset_server: Res<'w, AssetServer>,
}

impl PipelineAssets<'_> {
    /// What `pipeline` should compute now, or `None` while it or one of its scripts is still
    /// loading. If a step's script has not changed, its GPU pipelines are taken from `programs`.
    /// Afterwards, `programs` holds those of the current steps.
    pub(super) fn wanted(
        &self,
        pipeline: &SdfPipeline,
        programs: &mut StepPrograms,
    ) -> Option<Wanted> {
        let model_unit = pipeline.model_unit;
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
            .map(|step| self.wanted_step(step, model_unit, programs))
            .collect::<Option<_>>()?;
        let wanted = Wanted { error: None, steps };
        programs.hold(wanted.programs().cloned());
        Some(wanted)
    }

    /// What `step` should compute now on a model whose units are `model_unit` long, or `None`
    /// while its script is still loading.
    fn wanted_step(
        &self,
        step: &PipelineStep,
        model_unit: Option<ModelUnit>,
        programs: &StepPrograms,
    ) -> Option<(StepKey, StepPlan)> {
        if !step.enabled {
            return Some((StepKey::Pass, StepPlan::Pass(None)));
        }
        match &step.kind {
            StepKind::Script(script) => self.wanted_script(script, model_unit, programs),
            StepKind::BuiltIn(built_in) => Some((
                StepKey::BuiltIn(built_in.clone()),
                StepPlan::Run(Arc::new(StepProgram::built_in(built_in))),
            )),
        }
    }

    /// What a step that runs the script `source` should compute now, or `None` while the script
    /// is still loading.
    fn wanted_script(
        &self,
        source: &Handle<ScriptSource>,
        model_unit: Option<ModelUnit>,
        programs: &StepPrograms,
    ) -> Option<(StepKey, StepPlan)> {
        let pass = |error| Some((StepKey::Pass, StepPlan::Pass(Some(error))));
        let id = source.id();
        let compiled = self.scripts.get(id);
        let Some((revision, script)) = compiled.and_then(|compiled| compiled.latest()) else {
            return match compiled {
                Some(_) => pass(StepError::NoVersionCompiles),
                // Wait if a version may compile soon. The script is either still loading, or it
                // has loaded and compiles in this frame.
                None if self.sources.contains(id)
                    || self.asset_server.load_state(id).is_loading() =>
                {
                    None
                }
                // The script failed to load, or was removed.
                None => pass(StepError::ScriptNotLoaded),
            };
        };
        let values = match script.values_on(model_unit, &[]) {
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

    /// Whether the current text of every enabled step's script has compiled, or failed to. If a
    /// script is edited in this frame, it compiles in a later one. Until then, the steps run its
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

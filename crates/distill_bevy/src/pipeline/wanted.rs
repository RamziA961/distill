//! What an entity's pipeline should compute now. From the current state of the pipeline and its
//! scripts, this works out what each step runs, or why it cannot run.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

use bevy::{ecs::system::SystemParam, prelude::*};
use distill_core::{
    ModelUnit,
    object::{BuiltIn, Operation},
};
use distill_script::ScriptValues;

use super::{
    Pipeline, PipelineStep, SdfPipeline, StepKind,
    status::{Problems, StepError},
};
use crate::{
    ScriptModules, ScriptSource, Scripts,
    steps::{StepProgram, StepPrograms},
};

/// What a step computes. This is compared to decide whether the step has to run again.
#[derive(Clone, Debug, PartialEq, Hash)]
pub(super) enum StepKey {
    /// Passes its input through, because it is switched off or the steps have never all worked.
    Pass,
    Script {
        script: AssetId<ScriptSource>,
        revision: u64,
        /// Versions of a script that only differ in their values share this number: see
        /// [`distill_script::Script::wording`].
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
    /// The number of each of these steps in the pipeline, which also counts those that do not run.
    pub(super) numbers: Arc<[usize]>,
}

/// What a step does.
#[derive(Clone)]
pub(super) enum StepPlan {
    Pass,
    Run(Arc<StepProgram>),
}

impl StepPlan {
    /// What the step runs, or `None` if it passes its input through.
    pub(super) fn program(&self) -> Option<&Arc<StepProgram>> {
        match self {
            Self::Pass => None,
            Self::Run(program) => Some(program),
        }
    }
}

/// The steps of an entity as they were when all of them last worked. They keep running while one of
/// the current steps is broken, so that the model is always what one whole pipeline makes.
#[derive(Component, Default)]
pub(crate) struct LastWorking(Option<Working>);

struct Working {
    pipeline: AssetId<Pipeline>,
    /// What each step was, to tell whether the current steps are still the same ones.
    identities: Vec<StepIdentity>,
    steps: Vec<(StepKey, StepPlan)>,
    /// The one of `steps` that is previewed.
    preview: Option<usize>,
}

/// What stays the same about a step while its script and its values are edited.
#[derive(PartialEq)]
enum StepIdentity {
    Script(AssetId<ScriptSource>),
    BuiltIn(Operation),
}

impl From<&PipelineStep> for StepIdentity {
    fn from(step: &PipelineStep) -> Self {
        match &step.kind {
            StepKind::Script(script) => Self::Script(script.id()),
            StepKind::BuiltIn(built_in) => Self::BuiltIn(built_in.operation()),
        }
    }
}

impl LastWorking {
    /// The steps that last worked, if they were those of `pipeline`.
    fn of(&self, pipeline: AssetId<Pipeline>) -> Option<&Working> {
        self.0.as_ref().filter(|last| last.pipeline == pipeline)
    }

    /// What is wanted instead of the steps of `pipeline`, of which some are broken: see `errors`.
    /// `identities` says what these steps are, and `preview` is the one that is previewed.
    fn instead_of(
        &mut self,
        pipeline: AssetId<Pipeline>,
        identities: &[StepIdentity],
        preview: Option<usize>,
        errors: Vec<Option<StepError>>,
    ) -> Wanted {
        let last = self.0.as_mut().filter(|last| last.pipeline == pipeline);
        let older = last.is_some();
        let (steps, preview) = match last {
            Some(last) => {
                // If steps were added, removed or moved, the number may now be that of another step,
                // and the preview stays as it was. The result can always be shown.
                if preview.is_none() || last.identities == identities {
                    last.preview = preview;
                }
                (last.steps.clone(), last.preview)
            }
            // These steps have never all worked, so there is no model that they make.
            None => (vec![(StepKey::Pass, StepPlan::Pass); errors.len()], None),
        };
        Wanted {
            steps,
            preview,
            problems: Problems {
                pipeline: None,
                steps: errors,
                older,
            },
        }
    }
}

/// What an entity's pipeline should compute now. Without a pipeline, this is nothing.
#[derive(Default)]
pub(super) struct Wanted {
    /// Each step's key and plan. While a step is broken, these are the steps that last worked.
    pub(super) steps: Vec<(StepKey, StepPlan)>,
    /// The one of these steps whose output is previewed.
    pub(super) preview: Option<usize>,
    /// What is wrong with the pipeline as it is now.
    pub(super) problems: Problems,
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
            numbers: (self.running().into_iter().enumerate())
                .filter_map(|(step, runs)| runs.then_some(step))
                .collect(),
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
    modules: Res<'w, Assets<ScriptModules>>,
    asset_server: Res<'w, AssetServer>,
}

impl PipelineAssets<'_> {
    /// What `pipeline` should compute now, or `None` while it or one of its scripts is still
    /// loading. If a step's script has not changed, its GPU pipelines are taken from `programs`.
    /// Afterwards, `programs` holds those of the current steps.
    ///
    /// If all steps work, `last` becomes these steps. If one is broken, the steps in `last` are what
    /// is wanted instead.
    pub(super) fn wanted(
        &self,
        pipeline: &SdfPipeline,
        programs: &mut StepPrograms,
        last: &mut LastWorking,
    ) -> Option<Wanted> {
        let SdfPipeline {
            model_unit,
            preview,
            ..
        } = *pipeline;
        let id = pipeline.pipeline.id();
        let Some(pipeline) = self.pipelines.get(id) else {
            let loading = self.asset_server.load_state(id).is_loading();
            return (!loading).then(|| Wanted {
                problems: Problems {
                    pipeline: Some(StepError::PipelineNotLoaded),
                    ..default()
                },
                ..default()
            });
        };
        let steps = pipeline
            .steps
            .iter()
            .map(|step| self.wanted_step(step, model_unit, programs))
            .collect::<Option<Vec<_>>>()?;
        // A program that the GPU refused is held as well. Otherwise it would be built again, only
        // to be refused again.
        let last_steps = last.of(id).map_or(&[][..], |last| &last.steps);
        let held = steps.iter().flatten().chain(last_steps);
        programs.hold(held.filter_map(|(_, plan)| plan.program().cloned()));

        let steps: Vec<_> = steps
            .into_iter()
            .map(|step| {
                let step = step?;
                let refusal = step.1.program().and_then(|program| program.refusal());
                refusal.map_or(Ok(step), |error| Err(error.into()))
            })
            .collect();
        let errors = steps.iter().map(|step| step.as_ref().err().cloned());
        let errors: Vec<_> = errors.collect();
        let identities: Vec<_> = pipeline.steps.iter().map(StepIdentity::from).collect();
        let Ok(steps) = steps.into_iter().collect::<Result<Vec<_>, _>>() else {
            return Some(last.instead_of(id, &identities, preview, errors));
        };

        // Until the GPU has accepted every step, one of them may still turn out to be broken.
        let mut running = steps.iter().filter_map(|(_, plan)| plan.program());
        if running.all(|program| program.is_accepted()) {
            last.0 = Some(Working {
                pipeline: id,
                identities,
                steps: steps.clone(),
                preview,
            });
        }
        Some(Wanted {
            steps,
            preview,
            problems: Problems {
                steps: errors,
                ..default()
            },
        })
    }

    /// What `step` should compute now on a model whose units are `model_unit` long, or why it cannot.
    /// This is `None` while its script is still loading.
    fn wanted_step(
        &self,
        step: &PipelineStep,
        model_unit: Option<ModelUnit>,
        programs: &StepPrograms,
    ) -> Option<Result<(StepKey, StepPlan), StepError>> {
        if !step.enabled {
            return Some(Ok((StepKey::Pass, StepPlan::Pass)));
        }
        match &step.kind {
            StepKind::Script(script) => self.wanted_script(script, model_unit, programs),
            StepKind::BuiltIn(built_in) => Some(Ok((
                StepKey::BuiltIn(built_in.clone()),
                StepPlan::Run(Arc::new(StepProgram::built_in(built_in))),
            ))),
        }
    }

    /// What a step that runs the script `source` should compute now, or why it cannot. This is `None`
    /// while the script is still loading.
    fn wanted_script(
        &self,
        source: &Handle<ScriptSource>,
        model_unit: Option<ModelUnit>,
        programs: &StepPrograms,
    ) -> Option<Result<(StepKey, StepPlan), StepError>> {
        let id = source.id();
        let compiled = self.scripts.get(id);
        if compiled.is_some_and(|compiled| compiled.error().is_some()) {
            return Some(Err(StepError::DoesNotCompile));
        }
        let Some((revision, script)) = compiled.and_then(|compiled| compiled.latest()) else {
            // Wait if it may compile soon. It is either still loading, or it has loaded and compiles
            // in this frame. Otherwise it failed to load, or was removed.
            let waiting =
                self.sources.contains(id) || self.asset_server.load_state(id).is_loading();
            return (!waiting).then_some(Err(StepError::ScriptNotLoaded));
        };
        let values = match script.values_on(model_unit, &[]) {
            Ok(values) => values,
            Err(error) => return Some(Err(error.into())),
        };
        let key = StepKey::Script {
            script: id,
            revision,
            wording: script.wording(),
            values: values.clone(),
        };
        let program = StepProgram::Script(programs.get(script, values));
        Some(Ok((key, StepPlan::Run(Arc::new(program)))))
    }

    /// Whether the current text of every enabled step's script, and of all modules, has compiled, or
    /// failed to. If one is edited in this frame, it compiles in a later one. Until then, the steps
    /// run its last version. Modules count even if no step uses them, so that what is wrong with them
    /// is known.
    pub(super) fn scripts_compiled(&self, pipeline: &SdfPipeline) -> bool {
        let mut modules = self.modules.iter();
        if !modules.all(|(id, texts)| self.scripts.are_current(id, texts)) {
            return false;
        }
        let Some(pipeline) = self.pipelines.get(&pipeline.pipeline) else {
            return true;
        };
        pipeline
            .steps
            .iter()
            .filter(|step| step.enabled)
            .filter_map(PipelineStep::script)
            .all(|script| match self.sources.get(script) {
                Some(source) => self.scripts.is_current(script.id(), source),
                None => !self.asset_server.load_state(script).is_loading(),
            })
    }
}

#[cfg(test)]
mod tests {
    use distill_script::Script;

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

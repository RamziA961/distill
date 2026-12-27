//! Running a pipeline's steps on the GPU: each step's [`StepProgram`], its script with its
//! values and what the GPU built from them, and [`GpuSteps`], which runs them.

use std::{
    ops::Range,
    sync::{Arc, OnceLock},
};

use bevy::{
    prelude::*,
    render::{render_resource::CommandEncoder, renderer::RenderDevice},
};
use distill_core::object::{BuiltIn, Operation, PERCENT};
use distill_gpu::{
    Banded, Building, LookStep, RemoveCrumbs, Script, ScriptError, ScriptStep, ScriptValues,
    SparseSdf, StepRunner, StepWork, TrueDistances,
};

/// A script's GPU pipelines. Building them takes from milliseconds to seconds, so each is
/// built once, when first needed, and shared by every [`ScriptProgram`] it can run.
struct Pipelines {
    script: Arc<Script>,
    /// The values they are built with, though they run any that share them.
    values: ScriptValues,
    step: OnceLock<Building<ScriptStep>>,
    look: OnceLock<Building<LookStep>>,
}

impl Pipelines {
    fn new(script: Arc<Script>, values: ScriptValues) -> Self {
        Self {
            script,
            values,
            step: OnceLock::new(),
            look: OnceLock::new(),
        }
    }

    /// Whether they run `script`, which they do whatever numbers it loads, with `values`.
    fn run(&self, script: &Script, values: &ScriptValues) -> bool {
        self.script.shares_programs(script) && self.values.share_pipelines(values)
    }
}

/// What a step runs on the GPU.
#[derive(Debug)]
pub(crate) enum StepProgram {
    Script(ScriptProgram),
    // What runs the built-in ones is built once, in [`GpuSteps`].
    TrueDistances,
    RemoveCrumbs {
        /// How large a piece must be to stay, as a share of the largest.
        least: f32,
    },
}

impl StepProgram {
    /// What runs `built_in`.
    pub(crate) fn built_in(built_in: &BuiltIn) -> Self {
        match built_in.operation() {
            Operation::TrueDistances => Self::TrueDistances,
            Operation::RemoveCrumbs => {
                let percent = built_in.value(PERCENT).expect("it is one of its settings");
                Self::RemoveCrumbs {
                    least: (percent / 100.0) as f32,
                }
            }
        }
    }

    /// Whether it must find its input's whole surface within the grid, not only what the
    /// steps after leave of it.
    pub(crate) fn needs_whole_surface(&self) -> bool {
        match self {
            Self::Script(_) => false,
            Self::TrueDistances | Self::RemoveCrumbs { .. } => true,
        }
    }

    /// Whether it may read its input past the surface: how far its input holds values in
    /// bricks then follows from how far its output does.
    pub(crate) fn reads_past_surface(&self) -> bool {
        match self {
            Self::Script(program) => program.pipelines.script.reads_input(),
            Self::TrueDistances => false,
            // It copies most of its input, so the input must hold all that the next step reads.
            Self::RemoveCrumbs { .. } => true,
        }
    }
}

/// A script built for the GPU, with its values. The pipelines last as long as any program
/// holds them.
pub(crate) struct ScriptProgram {
    pipelines: Arc<Pipelines>,
    values: ScriptValues,
}

impl ScriptProgram {
    pub(crate) fn new(script: Arc<Script>, values: ScriptValues) -> Self {
        Self {
            pipelines: Arc::new(Pipelines::new(script, values.clone())),
            values,
        }
    }

    /// What runs it, or why the GPU refuses it, once the GPU has said.
    fn step(
        &self,
        device: &RenderDevice,
        runner: &StepRunner,
    ) -> Option<Result<ScriptStep, ScriptError>> {
        let Pipelines {
            script,
            values,
            step,
            ..
        } = &*self.pipelines;
        let step = step
            .get_or_init(|| ScriptStep::new(device.wgpu_device(), runner, script, values.clone()))
            .poll()?;
        Some(step.map(|step| step.with_values(self.values.clone())))
    }

    /// What takes a rough look at it, or why the GPU refuses it, once the GPU has said.
    fn look(
        &self,
        device: &RenderDevice,
        runner: &StepRunner,
    ) -> Option<Result<LookStep, ScriptError>> {
        let Pipelines {
            script,
            values,
            look,
            ..
        } = &*self.pipelines;
        let look = look
            .get_or_init(|| LookStep::new(device.wgpu_device(), runner, script, values.clone()))
            .poll()?;
        Some(look.map(|look| look.with_values(self.values.clone())))
    }
}

impl std::fmt::Debug for ScriptProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("ScriptProgram")
            .field("values", &self.values)
            .finish_non_exhaustive()
    }
}

/// The programs of an entity's steps as they are now, so a run or a rough look builds only
/// those of steps whose scripts changed.
#[derive(Component, Default)]
pub(crate) struct StepPrograms(Vec<Arc<StepProgram>>);

impl StepPrograms {
    /// The program running `script` with `values`: with the pipelines of one held, if they
    /// run it, or new ones, held once [`Self::hold`] is given it.
    pub(crate) fn get(&self, script: &Arc<Script>, values: ScriptValues) -> ScriptProgram {
        let held = self
            .0
            .iter()
            .filter_map(|program| match &**program {
                StepProgram::Script(program) => Some(&program.pipelines),
                StepProgram::TrueDistances | StepProgram::RemoveCrumbs { .. } => None,
            })
            .find(|pipelines| pipelines.run(script, &values));
        match held {
            Some(pipelines) => ScriptProgram {
                pipelines: pipelines.clone(),
                values,
            },
            None => ScriptProgram::new(script.clone(), values),
        }
    }

    /// Holds `programs`, those the steps now run, and lets go of the rest.
    pub(crate) fn hold(&mut self, programs: impl Iterator<Item = Arc<StepProgram>>) {
        self.0 = programs.collect();
    }
}

/// What runs steps from one sparse field into another.
pub(crate) struct GpuSteps {
    runner: StepRunner,
    /// What a step that cannot run does instead: pass its input through, in a run and in
    /// a rough look.
    identity: ScriptStep,
    identity_look: LookStep,
    true_distances: TrueDistances,
    remove_crumbs: RemoveCrumbs,
}

impl GpuSteps {
    pub(crate) fn new(device: &RenderDevice) -> Result<Self, String> {
        let device = device.wgpu_device();
        let runner = StepRunner::new(device).map_err(|e| e.to_string())?;
        let (identity, identity_look) =
            Script::compile("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }")
                .and_then(|script| {
                    let values = script.values(&[])?;
                    Ok((
                        ScriptStep::new(device, &runner, &script, values.clone())
                            .unless_refused()?,
                        LookStep::new(device, &runner, &script, values).unless_refused()?,
                    ))
                })
                .map_err(|e| e.to_string())?;
        let true_distances = TrueDistances::new(device, &runner).map_err(|e| e.to_string())?;
        let remove_crumbs = RemoveCrumbs::new(device, &runner).map_err(|e| e.to_string())?;
        Ok(Self {
            runner,
            identity,
            identity_look,
            true_distances,
            remove_crumbs,
        })
    }

    /// Whether each of `programs` is built, or refused, for [`Self::work`] to be given it.
    /// Has any not yet begun built.
    pub(crate) fn are_built<'a>(
        &self,
        device: &RenderDevice,
        programs: impl Iterator<Item = &'a Arc<StepProgram>>,
    ) -> bool {
        all_built(programs, |program| {
            program.step(device, &self.runner).is_some()
        })
    }

    /// As [`Self::are_built`], for [`Self::corners_work`].
    pub(crate) fn looks_are_built<'a>(
        &self,
        device: &RenderDevice,
        programs: impl Iterator<Item = &'a Arc<StepProgram>>,
    ) -> bool {
        all_built(programs, |program| {
            program.look(device, &self.runner).is_some()
        })
    }

    /// The work running `program` from `input` into `output`. A script the GPU refuses
    /// passes its input through, and its error is given.
    ///
    /// # Panics
    ///
    /// Before [`Self::are_built`] says it is built.
    pub(crate) fn work(
        &self,
        device: &RenderDevice,
        program: &StepProgram,
        input: Banded,
        output: Banded,
    ) -> (StepWork, Option<ScriptError>) {
        let wgpu_device = device.wgpu_device();
        match program {
            StepProgram::Script(program) => {
                let built = program.step(device, &self.runner).expect(BUILT_FIRST);
                let step = built.as_ref().unwrap_or(&self.identity);
                let work = self.runner.work(wgpu_device, step, input, output);
                (work, built.err())
            }
            StepProgram::TrueDistances => {
                let work = self
                    .true_distances
                    .work(wgpu_device, &self.runner, input, output);
                (work, None)
            }
            StepProgram::RemoveCrumbs { least } => {
                let Self {
                    runner,
                    true_distances,
                    ..
                } = self;
                let work = (self.remove_crumbs).work(
                    wgpu_device,
                    runner,
                    true_distances,
                    *least,
                    input,
                    output,
                );
                (work, None)
            }
        }
    }

    /// The work running `program` from `input` into `output` at their cells' corners alone,
    /// nudging what it reads by `nudge`: see [`StepRunner::corners_work`]. A script the GPU
    /// refuses passes its input through, as in a run, which reports it.
    ///
    /// # Panics
    ///
    /// Before [`Self::looks_are_built`] says it is built.
    pub(crate) fn corners_work(
        &self,
        device: &RenderDevice,
        program: &StepProgram,
        input: &SparseSdf,
        output: Banded,
        nudge: f32,
    ) -> StepWork {
        let wgpu_device = device.wgpu_device();
        match program {
            StepProgram::Script(program) => {
                let built = program.look(device, &self.runner).expect(BUILT_FIRST);
                let look = built.as_ref().unwrap_or(&self.identity_look);
                self.runner
                    .corners_work(wgpu_device, look, input, output, nudge)
            }
            StepProgram::TrueDistances => {
                self.true_distances
                    .corners_work(wgpu_device, &self.runner, input, output)
            }
            // The corners cannot show which pieces are separate, so a rough look keeps everything.
            StepProgram::RemoveCrumbs { .. } => {
                self.runner
                    .corners_work(wgpu_device, &self.identity_look, input, output, nudge)
            }
        }
    }
}

const BUILT_FIRST: &str = "steps wait for what runs them to be built";

/// Whether `is_built` says so of every script of `programs`, asking of each, as that has it
/// built.
fn all_built<'a>(
    programs: impl Iterator<Item = &'a Arc<StepProgram>>,
    is_built: impl Fn(&ScriptProgram) -> bool,
) -> bool {
    programs.fold(true, |all, program| match &**program {
        StepProgram::Script(program) => is_built(program) && all,
        StepProgram::TrueDistances | StepProgram::RemoveCrumbs { .. } => all,
    })
}

/// The work of several steps, one after another: its items are all of theirs, in order.
pub(crate) struct StepsWork(Vec<StepWork>);

impl StepsWork {
    pub(crate) fn new(steps: Vec<StepWork>) -> Self {
        Self(steps)
    }

    /// How many steps' work it is.
    pub(crate) fn steps(&self) -> usize {
        self.0.len()
    }

    /// How many items it has.
    pub(crate) fn items(&self) -> u32 {
        self.0.iter().map(StepWork::items).sum()
    }

    /// Records `part` of its items, calling `done` after the last of each step's with the
    /// step's index: the next step may write over what it wrote.
    pub(crate) fn record_part(
        &self,
        device: &RenderDevice,
        encoder: &mut CommandEncoder,
        part: Range<u32>,
        mut done: impl FnMut(&mut CommandEncoder, usize),
    ) {
        let mut first = 0;
        for (index, step) in self.0.iter().enumerate() {
            let end = first + step.items();
            let part = part.start.max(first)..part.end.min(end);
            if !part.is_empty() {
                let last = part.end == end;
                let part = part.start - first..part.end - first;
                step.record_part(device.wgpu_device(), encoder, part);
                if last {
                    done(encoder, index);
                }
            }
            first = end;
        }
    }
}

impl std::fmt::Debug for GpuSteps {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("GpuSteps").finish_non_exhaustive()
    }
}

/// The render world's [`GpuSteps`], shared with the main world, which reads back steps'
/// outputs that were not kept.
#[derive(Resource, Clone)]
pub(crate) struct SharedSteps(pub(crate) Arc<GpuSteps>);

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "override amount: f32 = 0.5;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }";

    fn script() -> Arc<Script> {
        Arc::new(Script::compile(SOURCE).unwrap_or_else(|e| panic!("{e}")))
    }

    /// The program running `script` with `value` for its `amount`.
    fn amount(programs: &StepPrograms, script: &Arc<Script>, value: f64) -> ScriptProgram {
        programs.get(script, script.values(&[("amount", value)]).unwrap())
    }

    /// A step keeps its pipelines whatever its values become and wherever it moves among
    /// the steps; the same text compiled again gets new ones.
    #[test]
    fn a_step_keeps_its_pipelines_until_its_script_changes() {
        let script = script();
        let mut programs = StepPrograms::default();
        let first = amount(&programs, &script, 0.1);
        let other = amount(&programs, &self::script(), 0.1);
        let (pipelines, value) = (first.pipelines.clone(), first.values.clone());
        programs.hold(
            [other, first]
                .map(StepProgram::Script)
                .map(Arc::new)
                .into_iter(),
        );

        let moved = amount(&programs, &script, 0.2);
        assert!(Arc::ptr_eq(&moved.pipelines, &pipelines));
        assert_ne!(moved.values, value);
        let text = SOURCE.replace("0.5", "0.7");
        let rewritten = Arc::new(script.with_numbers_of(&text).unwrap());
        let rewritten = programs.get(&rewritten, rewritten.values(&[]).unwrap());
        assert!(Arc::ptr_eq(&rewritten.pipelines, &pipelines));
        let again = amount(&programs, &self::script(), 0.1);
        assert!(!Arc::ptr_eq(&again.pipelines, &pipelines));
    }

    /// Pipelines no step runs any more go, so a script edited does not gather them for each
    /// version it passed.
    #[test]
    fn pipelines_go_once_no_step_runs_them() {
        let mut programs = StepPrograms::default();
        let edited = [0.1, 0.2, 0.3].map(|value| {
            let program = amount(&programs, &script(), value);
            let pipelines = Arc::downgrade(&program.pipelines);
            programs.hold(std::iter::once(Arc::new(StepProgram::Script(program))));
            pipelines
        });
        assert_eq!(edited.map(|pipelines| pipelines.strong_count()), [0, 0, 1]);
    }
}

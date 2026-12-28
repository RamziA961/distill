//! Runs a pipeline's steps on the GPU. Each step has a [`StepProgram`]: its script with its
//! values, and what the GPU built from them. [`GpuSteps`] runs these.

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
    SparseSdf, StepRunner, StepWork, TrueDistances, shaders::ShaderError,
};

use crate::on_demand::{Compile, compiled};

/// The GPU pipelines of a script. Building them takes anywhere from milliseconds to seconds.
/// Each is therefore built once, when it is first needed, and shared by every [`ScriptProgram`]
/// that it can run.
struct Pipelines {
    script: Arc<Script>,
    /// The values that the pipelines are built with. They can also run other values, as long as
    /// the built-in ones are the same.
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

    /// Whether these pipelines can run `script` with `values`. Numbers that the script loads as
    /// it runs do not matter.
    fn run(&self, script: &Script, values: &ScriptValues) -> bool {
        self.script.shares_programs(script) && self.values.share_pipelines(values)
    }
}

/// What a step runs on the GPU.
#[derive(Debug)]
pub(crate) enum StepProgram {
    Script(ScriptProgram),
    // What runs the built-in steps is only built once, in [`GpuSteps`].
    TrueDistances,
    RemoveCrumbs {
        /// How large a piece must be to stay, as a fraction of the largest piece.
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

    /// Whether the step has to find the whole surface of its input within the grid, and not just
    /// the part that later steps leave of it.
    pub(crate) fn needs_whole_surface(&self) -> bool {
        match self {
            Self::Script(_) => false,
            Self::TrueDistances | Self::RemoveCrumbs { .. } => true,
        }
    }

    /// Whether the step may read its input away from the surface. How far its input holds values
    /// in bricks then depends on how far its output does.
    pub(crate) fn reads_past_surface(&self) -> bool {
        match self {
            Self::Script(program) => program.pipelines.script.reads_input(),
            Self::TrueDistances => false,
            // This copies most of its input, so the input must hold everything that the next
            // step reads.
            Self::RemoveCrumbs { .. } => true,
        }
    }
}

/// A script built for the GPU, with its values. The pipelines exist for as long as any program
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

    /// What runs the script, or why the GPU refuses it. `None` until the GPU has answered.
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

    /// What takes a rough look at the script, or why the GPU refuses it. `None` until the GPU
    /// has answered.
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

/// The programs of an entity's current steps. With these, a run or a rough look only has to
/// build the steps whose scripts have changed.
#[derive(Component, Default)]
pub(crate) struct StepPrograms(Vec<Arc<StepProgram>>);

impl StepPrograms {
    /// The program that runs `script` with `values`. If one of the programs held here has
    /// pipelines that can run it, those are used. Otherwise it gets new ones, which are held
    /// once the program is given to [`Self::hold`].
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

    /// Holds `programs`, which the steps now run, and lets go of all others.
    pub(crate) fn hold(&mut self, programs: impl Iterator<Item = Arc<StepProgram>>) {
        self.0 = programs.collect();
    }
}

/// Runs steps from one sparse field into another.
pub(crate) struct GpuSteps {
    runner: StepRunner,
    /// A step that passes its input through. This is used in place of a step that cannot run,
    /// both in a run and in a rough look.
    identity: ScriptStep,
    identity_look: LookStep,
    /// What the built-in steps need, compiled when one of them first runs.
    true_distances: OnceLock<TrueDistances>,
    remove_crumbs: OnceLock<RemoveCrumbs>,
}

impl GpuSteps {
    fn new(device: &RenderDevice) -> Result<Self, ShaderError> {
        let device = device.wgpu_device();
        let runner = StepRunner::new(device)?;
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
                .expect("the script has no mistakes, and any GPU accepts it");
        Ok(Self {
            runner,
            identity,
            identity_look,
            true_distances: OnceLock::new(),
            remove_crumbs: OnceLock::new(),
        })
    }

    fn true_distances(&self, device: &RenderDevice) -> &TrueDistances {
        let device = device.wgpu_device();
        (self.true_distances).get_or_init(|| compiled(TrueDistances::new(device, &self.runner)))
    }

    fn remove_crumbs(&self, device: &RenderDevice) -> &RemoveCrumbs {
        let device = device.wgpu_device();
        (self.remove_crumbs).get_or_init(|| compiled(RemoveCrumbs::new(device, &self.runner)))
    }

    /// Whether each of `programs` has been built or refused, so that it can be given to
    /// [`Self::work`]. Starts building any that have not been started yet.
    pub(crate) fn are_built<'a>(
        &self,
        device: &RenderDevice,
        programs: impl Iterator<Item = &'a Arc<StepProgram>>,
    ) -> bool {
        all_built(programs, |program| {
            program.step(device, &self.runner).is_some()
        })
    }

    /// The same as [`Self::are_built`], but for [`Self::corners_work`].
    pub(crate) fn looks_are_built<'a>(
        &self,
        device: &RenderDevice,
        programs: impl Iterator<Item = &'a Arc<StepProgram>>,
    ) -> bool {
        all_built(programs, |program| {
            program.look(device, &self.runner).is_some()
        })
    }

    /// The work that runs `program` from `input` into `output`. If the GPU refuses a script, the
    /// work passes its input through, and the error is returned.
    ///
    /// # Panics
    ///
    /// If [`Self::are_built`] has not yet said that the program is built.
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
                let work =
                    self.true_distances(device)
                        .work(wgpu_device, &self.runner, input, output);
                (work, None)
            }
            StepProgram::RemoveCrumbs { least } => {
                let work = self.remove_crumbs(device).work(
                    wgpu_device,
                    &self.runner,
                    self.true_distances(device),
                    *least,
                    input,
                    output,
                );
                (work, None)
            }
        }
    }

    /// The work that runs `program` from `input` into `output`, only at the corners of their
    /// cells. The values that it reads are moved by `nudge`: see [`StepRunner::corners_work`].
    /// If the GPU refuses a script, the work passes its input through, as it does in a run,
    /// which reports the error.
    ///
    /// # Panics
    ///
    /// If [`Self::looks_are_built`] has not yet said that the program is built.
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
                self.true_distances(device)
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

/// Whether `is_built` returns true for every script of `programs`. It is always called for each
/// of them, because calling it also starts building the script.
fn all_built<'a>(
    programs: impl Iterator<Item = &'a Arc<StepProgram>>,
    is_built: impl Fn(&ScriptProgram) -> bool,
) -> bool {
    programs.fold(true, |all, program| match &**program {
        StepProgram::Script(program) => is_built(program) && all,
        StepProgram::TrueDistances | StepProgram::RemoveCrumbs { .. } => all,
    })
}

/// The work of several steps, one after another. Its items are those of all the steps, in order.
pub(crate) struct StepsWork(Vec<StepWork>);

impl StepsWork {
    pub(crate) fn new(steps: Vec<StepWork>) -> Self {
        Self(steps)
    }

    /// The number of steps.
    pub(crate) fn steps(&self) -> usize {
        self.0.len()
    }

    /// The number of items.
    pub(crate) fn items(&self) -> u32 {
        self.0.iter().map(StepWork::items).sum()
    }

    /// Records `part` of the items. After the last item of each step, calls `done` with the
    /// step's index, because the next step may write over what that step wrote.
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

/// The render world's [`GpuSteps`]. The main world has them too, to read back outputs of steps
/// that were not kept.
#[derive(Clone)]
pub(crate) struct SharedSteps(pub(crate) Arc<GpuSteps>);

impl Compile for SharedSteps {
    fn compile(device: &RenderDevice) -> Result<Self, ShaderError> {
        GpuSteps::new(device).map(|steps| Self(Arc::new(steps)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "override amount: f32 = 0.5;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }";

    fn script() -> Arc<Script> {
        Arc::new(Script::compile(SOURCE).unwrap_or_else(|e| panic!("{e}")))
    }

    /// The program that runs `script` with `amount` set to `value`.
    fn amount(programs: &StepPrograms, script: &Arc<Script>, value: f64) -> ScriptProgram {
        programs.get(script, script.values(&[("amount", value)]).unwrap())
    }

    /// A step keeps its pipelines when its values change and when it moves to another position.
    /// If the same text is compiled again, it gets new ones.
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

    /// Pipelines are dropped when no step uses them any more. Editing a script therefore does
    /// not leave behind the pipelines of every version.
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

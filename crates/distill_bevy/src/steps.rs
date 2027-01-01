//! Runs a pipeline's steps on the GPU. Each step has a [`StepProgram`]: its script with its
//! values, and what the GPU built from them. [`GpuSteps`] runs these.

use std::{ops::Range, sync::Arc};

use bevy::{
    prelude::*,
    render::{render_resource::CommandEncoder, renderer::RenderDevice},
    tasks::futures_lite::future::zip,
};
use distill_core::object::{BuiltIn, Operation, PERCENT};
use distill_gpu::{
    Banded, LookStep, RemoveCrumbs, ScriptBuildError, ScriptStep, SparseSdf, StepRunner, StepWork,
    TrueDistances,
};
use distill_script::{Script, ScriptValues, shaders::ShaderError};

use crate::gpu::on_demand::{Compile, Later, compiled};

/// The GPU pipelines of a script. Building them takes anywhere from milliseconds to seconds.
/// Each is therefore built once, when it is first needed, and shared by every [`ScriptProgram`]
/// that it can run.
struct Pipelines {
    script: Arc<Script>,
    /// The values that the pipelines are built with. They can also run other values, as long as
    /// the built-in ones are the same.
    values: ScriptValues,
    step: Later<Result<ScriptStep, ScriptBuildError>>,
    look: Later<Result<LookStep, ScriptBuildError>>,
}

impl Pipelines {
    fn new(script: Arc<Script>, values: ScriptValues) -> Self {
        Self {
            script,
            values,
            step: Later::default(),
            look: Later::default(),
        }
    }

    /// Whether these pipelines can run `script` with `values`. Numbers that the script loads as
    /// it runs do not matter.
    fn run(&self, script: &Script, values: &ScriptValues) -> bool {
        self.script.shares_programs(script) && self.values.share_pipelines(values)
    }
}

/// What a step is run for. Each needs shaders of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// Computing its output.
    Run,
    /// A rough look or a forecast, for which it only runs at the corners of cells.
    Corners,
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

    /// Why the GPU refuses the step, if it has been found to. A rough look can find this out first.
    /// Once the step itself has been built, only that counts, so that a step which has been accepted
    /// is not refused later.
    pub(crate) fn refusal(&self) -> Option<ScriptBuildError> {
        let Self::Script(program) = self else {
            return None;
        };
        let pipelines = &program.pipelines;
        match pipelines.step.get() {
            Some(step) => step.as_ref().err().cloned(),
            None => pipelines.look.get()?.as_ref().err().cloned(),
        }
    }

    /// Whether the GPU has built what the step runs, and did not refuse it.
    pub(crate) fn is_accepted(&self) -> bool {
        match self {
            Self::Script(program) => matches!(program.pipelines.step.get(), Some(Ok(_))),
            Self::TrueDistances | Self::RemoveCrumbs { .. } => true,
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

    /// The script. Its own numbers may be out of date, as only [`Self::values`] count.
    pub(crate) fn script(&self) -> &Arc<Script> {
        &self.pipelines.script
    }

    /// The values that the script runs with.
    pub(crate) fn values(&self) -> &ScriptValues {
        &self.values
    }

    /// What runs the script, or why the GPU refuses it. `None` until it has been built.
    fn step(&self) -> Option<Result<ScriptStep, ScriptBuildError>> {
        let step = self.pipelines.step.get()?.as_ref();
        Some(
            step.map_err(Clone::clone)
                .map(|step| step.with_values(self.values.clone())),
        )
    }

    /// What takes a rough look at the script, or why the GPU refuses it. `None` until it has been
    /// built.
    fn look(&self) -> Option<Result<LookStep, ScriptBuildError>> {
        let look = self.pipelines.look.get()?.as_ref();
        Some(
            look.map_err(Clone::clone)
                .map(|look| look.with_values(self.values.clone())),
        )
    }

    /// Whether the GPU has built or refused what `purpose` needs.
    fn is_built(&self, purpose: Purpose) -> bool {
        match purpose {
            Purpose::Run => self.pipelines.step.get().is_some(),
            Purpose::Corners => self.pipelines.look.get().is_some(),
        }
    }

    /// Starts building what `purpose` needs, unless that has been done already.
    fn build(&self, device: &RenderDevice, steps: &Arc<GpuSteps>, purpose: Purpose) {
        let Pipelines {
            script,
            values,
            step,
            look,
        } = &*self.pipelines;
        let (device, steps) = (device.clone(), steps.clone());
        let (script, values) = (script.clone(), values.clone());
        match purpose {
            Purpose::Run => {
                step.get_or_make(|| async move {
                    ScriptStep::new(device.wgpu_device(), &steps.runner, &script, values).await
                });
            }
            Purpose::Corners => {
                look.get_or_make(|| async move {
                    LookStep::new(device.wgpu_device(), &steps.runner, &script, values).await
                });
            }
        }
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
    true_distances: Later<TrueDistances>,
    remove_crumbs: Later<RemoveCrumbs>,
}

impl GpuSteps {
    async fn new(device: &RenderDevice) -> Result<Self, ShaderError> {
        const FINE: &str = "the script has no mistakes, and any GPU accepts it";
        let device = device.wgpu_device();
        let runner = StepRunner::new(device).await?;
        let script = Script::compile("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }");
        let script = script.expect(FINE);
        let values = script.values(&[]).expect(FINE);
        let (identity, identity_look) = zip(
            ScriptStep::new(device, &runner, &script, values.clone()),
            LookStep::new(device, &runner, &script, values),
        )
        .await;
        let (identity, identity_look) = (identity.expect(FINE), identity_look.expect(FINE));
        Ok(Self {
            runner,
            identity,
            identity_look,
            true_distances: Later::default(),
            remove_crumbs: Later::default(),
        })
    }

    /// Whether `program` has been built or refused, so that it can run for `purpose`.
    pub(crate) fn is_built(&self, program: &StepProgram, purpose: Purpose) -> bool {
        match (program, purpose) {
            (StepProgram::Script(program), _) => program.is_built(purpose),
            (StepProgram::TrueDistances, _) => self.true_distances.get().is_some(),
            (StepProgram::RemoveCrumbs { .. }, Purpose::Run) => {
                self.true_distances.get().is_some() && self.remove_crumbs.get().is_some()
            }
            (StepProgram::RemoveCrumbs { .. }, Purpose::Corners) => true,
        }
    }

    /// Starts building each of `programs` that has not been built for `purpose` yet. Returns whether
    /// all of them have been built or refused. Call this once a frame until they are, and only then
    /// use [`Self::work`] or [`Self::corners_work`].
    pub(crate) fn build<'a>(
        self: &Arc<Self>,
        device: &RenderDevice,
        mut programs: impl Iterator<Item = &'a Arc<StepProgram>> + Clone,
        purpose: Purpose,
    ) -> bool {
        for program in programs.clone() {
            match &**program {
                StepProgram::Script(program) => program.build(device, self, purpose),
                StepProgram::TrueDistances => self.build_true_distances(device),
                StepProgram::RemoveCrumbs { .. } => {
                    self.build_true_distances(device);
                    let (device, steps) = (device.clone(), self.clone());
                    self.remove_crumbs.get_or_make(|| async move {
                        compiled(RemoveCrumbs::new(device.wgpu_device(), &steps.runner).await)
                    });
                }
            }
        }
        programs.all(|program| self.is_built(program, purpose))
    }

    fn build_true_distances(self: &Arc<Self>, device: &RenderDevice) {
        let (device, steps) = (device.clone(), self.clone());
        self.true_distances.get_or_make(|| async move {
            compiled(TrueDistances::new(device.wgpu_device(), &steps.runner).await)
        });
    }

    /// The work that runs `program` from `input` into `output`. If the GPU refuses a script, the
    /// work passes its input through, and the error is returned.
    ///
    /// # Panics
    ///
    /// If the program has not been built for [`Purpose::Run`].
    pub(crate) fn work(
        &self,
        device: &RenderDevice,
        program: &StepProgram,
        input: Banded,
        output: Banded,
    ) -> (StepWork, Option<ScriptBuildError>) {
        let wgpu_device = device.wgpu_device();
        match program {
            StepProgram::Script(program) => {
                let built = program.step().expect(BUILT_FIRST);
                let step = built.as_ref().unwrap_or(&self.identity);
                let work = self.runner.work(wgpu_device, step, input, output);
                (work, built.err())
            }
            StepProgram::TrueDistances => {
                let steps = self.true_distances.get().expect(BUILT_FIRST);
                (steps.work(wgpu_device, &self.runner, input, output), None)
            }
            StepProgram::RemoveCrumbs { least } => {
                let steps = self.remove_crumbs.get().expect(BUILT_FIRST);
                let work = steps.work(
                    wgpu_device,
                    &self.runner,
                    self.true_distances.get().expect(BUILT_FIRST),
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
    /// If the program has not been built for [`Purpose::Corners`].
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
                let built = program.look().expect(BUILT_FIRST);
                let look = built.as_ref().unwrap_or(&self.identity_look);
                self.runner
                    .corners_work(wgpu_device, look, input, output, nudge)
            }
            StepProgram::TrueDistances => {
                let steps = self.true_distances.get().expect(BUILT_FIRST);
                steps.corners_work(wgpu_device, &self.runner, input, output)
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

/// The main world has the steps too, to read back outputs of steps that were not kept. That is why
/// they are shared.
impl Compile for Arc<GpuSteps> {
    async fn compile(device: RenderDevice) -> Result<Self, ShaderError> {
        GpuSteps::new(&device).await.map(Self::new)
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
        let rewritten = Arc::new(script.with_numbers_of(&text, &default()).unwrap());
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

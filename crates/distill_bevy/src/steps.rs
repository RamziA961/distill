//! Running a pipeline's steps on the GPU: each step's [`StepProgram`], its script with its
//! values and what the GPU built from them, and [`GpuSteps`], which runs them.

use std::sync::{Arc, OnceLock};

use bevy::{
    prelude::*,
    render::{render_resource::CommandEncoder, renderer::RenderDevice},
};
use distill_gpu::{
    Band, BrickTally, LookStep, Script, ScriptError, ScriptStep, SparseSdf, StepRunner,
};

/// A step's script with its values, and the GPU pipelines running it. Building them takes
/// from milliseconds to seconds, so each is built once, when first needed: whoever runs the
/// step shares its program, and the pipelines last as long as anyone holds it.
pub(crate) struct StepProgram {
    script: Arc<Script>,
    values: Vec<(String, f64)>,
    step: OnceLock<Result<ScriptStep, ScriptError>>,
    look: OnceLock<Result<LookStep, ScriptError>>,
}

impl StepProgram {
    pub(crate) fn new(script: Arc<Script>, values: Vec<(String, f64)>) -> Self {
        Self {
            script,
            values,
            step: OnceLock::new(),
            look: OnceLock::new(),
        }
    }

    pub(crate) fn script(&self) -> &Script {
        &self.script
    }

    /// Whether it runs `script`, this very compile of it, with `values`, bit for bit, so a
    /// NaN is the same as itself.
    pub(crate) fn runs(&self, script: &Arc<Script>, values: &[(String, f64)]) -> bool {
        let bits = |(name, value): &(String, f64)| (name.clone(), value.to_bits());
        Arc::ptr_eq(&self.script, script)
            && self.values.iter().map(bits).eq(values.iter().map(bits))
    }

    /// What runs it, or why the GPU refuses it.
    fn step(&self, device: &RenderDevice, runner: &StepRunner) -> Result<&ScriptStep, ScriptError> {
        self.step
            .get_or_init(|| {
                ScriptStep::new(device.wgpu_device(), runner, &self.script, &self.values())
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// What takes a rough look at it, or why the GPU refuses it.
    fn look(&self, device: &RenderDevice, runner: &StepRunner) -> Result<&LookStep, ScriptError> {
        self.look
            .get_or_init(|| {
                LookStep::new(device.wgpu_device(), runner, &self.script, &self.values())
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn values(&self) -> Vec<(&str, f64)> {
        self.values.iter().map(|(n, v)| (n.as_str(), *v)).collect()
    }
}

impl std::fmt::Debug for StepProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("StepProgram")
            .field("values", &self.values)
            .finish_non_exhaustive()
    }
}

/// The programs of an entity's steps as they are now, so a run or a rough look builds only
/// those of steps that changed.
#[derive(Component, Default)]
pub(crate) struct StepPrograms(Vec<Arc<StepProgram>>);

impl StepPrograms {
    /// The program running `script` with `values`: the one held, if it is, or a new one,
    /// held once [`Self::hold`] is given it.
    pub(crate) fn get(&self, script: &Arc<Script>, values: &[(String, f64)]) -> Arc<StepProgram> {
        self.0
            .iter()
            .find(|program| program.runs(script, values))
            .cloned()
            .unwrap_or_else(|| Arc::new(StepProgram::new(script.clone(), values.to_vec())))
    }

    /// Holds `programs`, those the steps now run, and lets go of the rest.
    pub(crate) fn hold(&mut self, programs: impl Iterator<Item = Arc<StepProgram>>) {
        self.0 = programs.collect();
    }
}

/// A sparse field, and how far from its surface it holds values in bricks.
#[derive(Clone, Copy)]
pub(crate) struct Banded<'a> {
    pub(crate) field: &'a SparseSdf,
    pub(crate) band: Band,
}

/// What runs steps from one sparse field into another.
pub(crate) struct GpuSteps {
    runner: StepRunner,
    /// What a step that cannot run does instead: pass its input through, in a run and in
    /// a rough look.
    identity: ScriptStep,
    identity_look: LookStep,
}

impl GpuSteps {
    pub(crate) fn new(device: &RenderDevice) -> Result<Self, String> {
        let device = device.wgpu_device();
        let runner = StepRunner::new(device).map_err(|e| e.to_string())?;
        let (identity, identity_look) =
            Script::compile("fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }")
                .and_then(|script| {
                    Ok((
                        ScriptStep::new(device, &runner, &script, &[])?,
                        LookStep::new(device, &runner, &script, &[])?,
                    ))
                })
                .map_err(|e| e.to_string())?;
        Ok(Self {
            runner,
            identity,
            identity_look,
        })
    }

    /// Records running `program` from `input` into `output`, and counting the bricks it
    /// asks for into `tally` if given. A script the GPU refuses passes its input through,
    /// and its error is returned.
    pub(crate) fn run(
        &self,
        device: &RenderDevice,
        encoder: &mut CommandEncoder,
        program: &StepProgram,
        input: Banded,
        output: Banded,
        tally: Option<&mut BrickTally>,
    ) -> Result<(), ScriptError> {
        let built = program.step(device, &self.runner);
        self.runner.run(
            device.wgpu_device(),
            encoder,
            built.as_ref().unwrap_or(&&self.identity),
            input.field,
            input.band,
            output.field,
            output.band,
        );
        if let Some(tally) = tally {
            tally.record(encoder, output.field);
        }
        built.map(|_| ())
    }

    /// Records running `program` from `input` into `output` at their cells' corners alone,
    /// nudging what it reads by `nudge`: see [`StepRunner::run_corners`]. A script the GPU
    /// refuses passes its input through, and its error is returned.
    pub(crate) fn run_corners(
        &self,
        device: &RenderDevice,
        encoder: &mut CommandEncoder,
        program: &StepProgram,
        input: &SparseSdf,
        output: &SparseSdf,
        nudge: f32,
    ) -> Result<(), ScriptError> {
        let built = program.look(device, &self.runner);
        self.runner.run_corners(
            device.wgpu_device(),
            encoder,
            built.as_ref().unwrap_or(&&self.identity_look),
            input,
            output,
            nudge,
        );
        built.map(|_| ())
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

    fn script() -> Arc<Script> {
        let source = "override amount: f32 = 0.5;
            fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }";
        Arc::new(Script::compile(source).unwrap_or_else(|e| panic!("{e}")))
    }

    fn amount(value: f64) -> Vec<(String, f64)> {
        vec![("amount".into(), value)]
    }

    /// A step keeps its program while its script and values stay the same, wherever it
    /// moves among the steps; a new value, or the same text compiled again, makes a new one.
    #[test]
    fn a_step_keeps_its_program_until_it_changes() {
        let script = script();
        let mut programs = StepPrograms::default();
        let [first, second] = [0.1, 0.2].map(|value| programs.get(&script, &amount(value)));
        programs.hold([second.clone(), first.clone()].into_iter());

        assert!(Arc::ptr_eq(&programs.get(&script, &amount(0.1)), &first));
        assert!(Arc::ptr_eq(&programs.get(&script, &amount(0.2)), &second));
        for changed in [
            programs.get(&script, &amount(0.3)),
            programs.get(&self::script(), &amount(0.1)),
        ] {
            assert!(!Arc::ptr_eq(&changed, &first));
        }
    }

    /// Programs no step runs any more go, and their pipelines with them, so a value dragged
    /// does not gather one for each value it passed.
    #[test]
    fn a_program_goes_once_no_step_runs_it() {
        let script = script();
        let mut programs = StepPrograms::default();
        let dragged = [0.1, 0.2, 0.3].map(|value| {
            let program = programs.get(&script, &amount(value));
            programs.hold(std::iter::once(program.clone()));
            Arc::downgrade(&program)
        });
        assert_eq!(dragged.map(|program| program.strong_count()), [0, 0, 1]);
    }
}

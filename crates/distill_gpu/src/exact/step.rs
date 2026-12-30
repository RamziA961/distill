//! Runs a pipeline's steps at a list of points.

use std::{pin::Pin, time::Instant};

use super::{
    LABEL,
    asking::{Asking, Needs},
    pace::Pace,
    points::PointBuffers,
    runner::{Runner, dispatch},
};
use crate::{
    ReadbackError, Script, ScriptError, ScriptValues, compiling::checked_pipelines,
    step::value_uniforms, wgpu_helpers::buffer_group,
};

/// A script that is ready to run at any points, with values for its parameters.
pub(super) struct Step {
    run: wgpu::ComputePipeline,
    values: wgpu::BindGroup,
    /// Whether it uses the distance that the step before left at the same point.
    uses_distance: bool,
    /// What it asks for its input at other points with, if it does that.
    asking: Option<Asking>,
    pace: Pace,
}

/// Runs `steps` one after another at the first `count` of `points`, which then have the distance
/// after the last step.
///
/// This is boxed because a step can ask for the distance at other points. The steps before it then
/// run there, which is a call of this function inside itself.
pub(super) fn run_all<'a>(
    runner: &'a Runner,
    steps: &'a mut [Step],
    points: &'a PointBuffers,
    count: u32,
) -> Pin<Box<dyn Future<Output = Result<(), ReadbackError>> + Send + 'a>> {
    Box::pin(async move {
        if steps.is_empty() {
            points.fill(&runner.queue, count, runner.blank);
        }
        // Whatever came before a step that ignores its distance makes no difference to it here.
        let first = steps.iter().rposition(|step| !step.uses_distance);
        let first = first.unwrap_or_default();
        for i in first..steps.len() {
            let (before, rest) = steps.split_at_mut(i);
            let list = List {
                points,
                count,
                starts: i == first,
            };
            rest[0].run(runner, before, list).await?;
        }
        Ok(())
    })
}

/// What a step runs at.
struct List<'a> {
    points: &'a PointBuffers,
    count: u32,
    /// Whether no step has run at these points yet.
    starts: bool,
}

impl Step {
    pub async fn new(
        runner: &Runner,
        script: &Script,
        values: &ScriptValues,
    ) -> Result<Self, ScriptError> {
        let [run] = checked_pipelines(
            &runner.device,
            LABEL,
            &runner.script_layout(script.reads_elsewhere()),
            script.at_points()?,
            ["distill_script_points"],
            &values.constants(),
        )
        .await
        .map_err(|error| ScriptError::Pipeline(error.to_string()))?;
        let [values, model_unit] = value_uniforms(&runner.device, Some(values));
        let values = [(4, &values), (5, &model_unit)];
        Ok(Self {
            run,
            values: buffer_group(&runner.device, LABEL, &runner.values_layout, &values),
            uses_distance: script.uses_distance(),
            asking: script.reads_elsewhere().then(|| Asking::new(runner)),
            pace: Pace::new(),
        })
    }

    /// Runs the step at all points of `list`. `before` are the steps before it.
    async fn run(
        &mut self,
        runner: &Runner,
        before: &mut [Step],
        list: List<'_>,
    ) -> Result<(), ReadbackError> {
        let mut first = 0;
        while first < list.count {
            let room = self.asking.as_ref().map_or(u32::MAX, Asking::most_points);
            let count = self.pace.points().min(room).min(list.count - first);
            let group = list.points.group(runner, first, count, list.starts);
            // A step that asks runs again and again, until it knows all that it asks for.
            loop {
                let groups = [
                    Some(&runner.grid),
                    Some(&group),
                    self.asking.as_ref().map(|asking| &asking.group),
                    Some(&self.values),
                ];
                let mut encoder = runner.device.create_command_encoder(&Default::default());
                dispatch(&mut encoder, &self.run, &groups, count);
                let started = Instant::now();
                let needs = match &self.asking {
                    Some(asking) => asking.needs(runner, encoder).await?,
                    None => {
                        runner.submit(encoder).await?;
                        Needs::default()
                    }
                };
                self.pace.took(count, started.elapsed());
                if let Some(asking) = &mut self.asking {
                    if needs.asked > 0 {
                        run_all(runner, before, &asking.asked, needs.asked).await?;
                        asking.answer(runner, needs.asked).await?;
                    }
                    if asking.make_room(&needs) {
                        // Start over at the same point, as there may now be room for fewer.
                        break;
                    }
                }
                if needs.asked == 0 {
                    list.points.keep_results(runner, first, count);
                    first += count;
                    break;
                }
            }
        }
        Ok(())
    }
}

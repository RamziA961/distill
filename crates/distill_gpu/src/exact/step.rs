//! Runs a pipeline's steps at a list of points.

use std::pin::Pin;

use super::{
    LABEL,
    asking::{Asking, Needs},
    pace::{Pace, Stopwatch, submissions},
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
    /// Whether it asks for all that it needs of the steps before it: see
    /// [`Script::only_reads_elsewhere`].
    only_asks: bool,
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
        // A step that asks for all that it needs does not need the ones before it to run here.
        let first = steps.iter().rposition(|step| step.only_asks);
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
    /// `sharing` is the number of steps that ask for their input at other points.
    pub async fn new(
        runner: &Runner,
        sharing: u32,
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
            only_asks: script.only_reads_elsewhere(),
            asking: script
                .reads_elsewhere()
                .then(|| Asking::new(runner, sharing)),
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
            let parts: Vec<_> = submissions(count)
                .map(|part| {
                    let points = part.len() as u32;
                    (list.points.group(runner, first, part, list.starts), points)
                })
                .collect();
            // A step that asks runs again and again, until it knows all that it asks for.
            loop {
                if let Some(asking) = &self.asking {
                    asking.begin(runner);
                }
                let watch = Stopwatch::start(runner);
                let encoder = || runner.device.create_command_encoder(&Default::default());
                let mut last = encoder();
                watch.begin(&mut last);
                for (i, (points, count)) in parts.iter().enumerate() {
                    if i > 0 {
                        let full = std::mem::replace(&mut last, encoder());
                        runner.queue.submit([full.finish()]);
                    }
                    let groups = [
                        Some(&runner.grid),
                        Some(points),
                        self.asking.as_ref().map(|asking| &asking.group),
                        Some(&self.values),
                    ];
                    dispatch(&mut last, &self.run, &groups, *count);
                }
                watch.end(&mut last);
                let timer = watch.timer.as_ref();
                let needs = match &self.asking {
                    Some(asking) => asking.needs(runner, last, timer).await?,
                    None => {
                        runner.submit(last, timer).await?;
                        Needs::default()
                    }
                };
                if let Some(took) = watch.took() {
                    self.pace.took(count, took);
                }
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

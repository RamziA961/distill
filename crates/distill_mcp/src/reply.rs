//! The answer to a command that changes the object. It says what the command did and what needs
//! attention, instead of giving the whole status, which grows with every step.

use distill_protocol::{Coarsened, CompileError, Effect, ModelStatus, Status, StepStatus};
use serde::Serialize;
use serde_json::Value;

/// The answer to a command, given once its change has run. Any field with nothing to say is left
/// out.
#[derive(Debug, Serialize)]
pub struct Reply {
    #[serde(skip_serializing_if = "Value::is_null")]
    outcome: Value,
    /// Whether the change has finished running. It is false only if the wait for it ran out.
    settled: bool,
    /// How steep the result is, to two decimals. A true distance is 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    steepness: Option<f64>,
    /// Every step's name in order, or none for a step without a name. This is given after a
    /// command that can renumber the steps.
    #[serde(skip_serializing_if = "Option::is_none")]
    steps: Option<Vec<Option<String>>>,
    /// The indices of the steps that are off, if any are.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    steps_off: Vec<usize>,
    /// The model and its grid, after a command that replaces or resizes them.
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<ModelStatus>,
    /// The step that renders show instead of the result.
    #[serde(skip_serializing_if = "Option::is_none")]
    preview: Option<usize>,
    #[serde(flatten)]
    trouble: Trouble,
}

/// Everything that is wrong, whichever change caused it.
#[derive(Debug, Default, Serialize)]
struct Trouble {
    /// Why the pipeline could not run at all.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    failing_steps: Vec<FailingStep>,
    /// The faces of the grid where the result is cut off.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cut: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    coarsened: Option<Coarsened>,
}

/// A step that does not compile, does not run or is not exact.
#[derive(Debug, Serialize)]
struct FailingStep {
    step: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compile_error: Option<CompileError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    step_error: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    leaked: bool,
}

impl Reply {
    /// The answer to a command with this `effect`, given its `outcome` and the app's `status`
    /// afterwards.
    pub fn new(effect: Effect, outcome: Value, status: Status) -> Self {
        let renumbers = matches!(effect, Effect::ReordersSteps | Effect::ReplacesObject);
        let remodels = matches!(effect, Effect::ResizesGrid | Effect::ReplacesObject);
        let pipeline = status.pipeline.as_ref();
        let listed = pipeline
            .filter(|_| renumbers)
            .map(|pipeline| &pipeline.steps);
        Self {
            outcome,
            settled: pipeline.is_none_or(|pipeline| pipeline.settled),
            steepness: pipeline.map(|pipeline| two_decimals(pipeline.steepness)),
            steps: listed.map(|steps| steps.iter().map(|step| step.name.clone()).collect()),
            steps_off: listed
                .into_iter()
                .flatten()
                .enumerate()
                .filter(|(_, step)| !step.enabled)
                .map(|(index, _)| index)
                .collect(),
            preview: pipeline.and_then(|pipeline| pipeline.preview),
            trouble: Trouble::new(&status),
            model: status.model.filter(|_| remodels),
        }
    }
}

impl Trouble {
    fn new(status: &Status) -> Self {
        let grid = status.model.as_ref().and_then(|model| model.grid.as_ref());
        let pipeline = status.pipeline.as_ref();
        let steps = pipeline.map_or(&[][..], |pipeline| &pipeline.steps);
        Self {
            error: pipeline.and_then(|pipeline| pipeline.error.clone()),
            failing_steps: steps
                .iter()
                .enumerate()
                .filter_map(|(index, step)| FailingStep::new(index, step))
                .collect(),
            cut: grid.map(|grid| grid.cut.clone()).unwrap_or_default(),
            coarsened: grid.and_then(|grid| grid.coarsened.clone()),
        }
    }
}

impl FailingStep {
    /// What is wrong with `step`, if anything is.
    fn new(index: usize, step: &StepStatus) -> Option<Self> {
        let failing = step.compile_error.is_some() || step.step_error.is_some() || step.leaked;
        failing.then(|| Self {
            step: index,
            name: step.name.clone(),
            compile_error: step.compile_error.clone(),
            step_error: step.step_error.clone(),
            leaked: step.leaked,
        })
    }
}

fn two_decimals(value: f32) -> f64 {
    (f64::from(value) * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A status of the app with the steps "body" and "hollow", modified by `change`.
    fn status(change: impl FnOnce(&mut Value)) -> Status {
        let step = |name: &str| {
            json!({
                "name": name,
                "enabled": true,
                "compile_error": null,
                "step_error": null,
                "parameters": [{
                    "name": "width", "type": "f32", "value": 1.0,
                }],
            })
        };
        let bounds = json!({ "min": [-1, -1, -1], "max": [1, 1, 1], "size": [2, 2, 2] });
        let mut status = json!({
            "object": null,
            "model": { "bounds": bounds, "grid": {
                "min": [-1, -1, -1], "max": [1, 1, 1], "resolution": [64, 64, 64],
                "voxel_size": 0.03, "room": { "low": [0, 0, 0], "high": [0, 0, 0] }, "cut": [],
            }},
            "pipeline": {
                "settled": true,
                "steps": [step("body"), step("hollow")],
                "preview": null,
                "error": null,
                "steepness": 1.1816,
            },
            "frame_time_ms": 16.0,
        });
        change(&mut status);
        serde_json::from_value(status).unwrap()
    }

    fn reply(effect: Effect, outcome: Value, status: Status) -> Value {
        serde_json::to_value(Reply::new(effect, outcome, status)).unwrap()
    }

    #[test]
    fn a_change_that_went_well_is_answered_briefly() {
        assert_eq!(
            reply(Effect::KeepsSteps, json!({ "step": 1 }), status(|_| {})),
            json!({ "outcome": { "step": 1 }, "settled": true, "steepness": 1.18 })
        );
        assert_eq!(
            reply(Effect::KeepsSteps, Value::Null, status(|_| {})),
            json!({ "settled": true, "steepness": 1.18 })
        );
    }

    #[test]
    fn what_is_wrong_is_told_whichever_step_was_changed() {
        let status = status(|status| {
            status["pipeline"]["steps"][0]["leaked"] = json!(true);
            status["pipeline"]["steps"][1]["compile_error"] =
                json!({ "message": "no such name", "line": 3 });
            status["model"]["grid"]["cut"] = json!(["+y"]);
        });
        let reply = reply(Effect::KeepsSteps, Value::Null, status);
        assert_eq!(
            reply["failing_steps"],
            json!([
                { "step": 0, "name": "body", "leaked": true },
                { "step": 1, "name": "hollow",
                  "compile_error": { "message": "no such name", "line": 3 } },
            ])
        );
        assert_eq!(reply["cut"], json!(["+y"]));
    }

    #[test]
    fn commands_that_renumber_steps_list_them() {
        let reply = reply(Effect::ReordersSteps, Value::Null, status(|_| {}));
        assert_eq!(reply["steps"], json!(["body", "hollow"]));
        assert!(reply.get("steps_off").is_none());
    }

    #[test]
    fn listed_steps_tell_which_are_off_or_have_no_name() {
        let status = status(|status| {
            status["pipeline"]["steps"][0]["name"] = Value::Null;
            status["pipeline"]["steps"][1]["enabled"] = json!(false);
        });
        let reply = reply(Effect::ReplacesObject, Value::Null, status);
        assert_eq!(reply["steps"], json!([null, "hollow"]));
        assert_eq!(reply["steps_off"], json!([1]));
    }

    #[test]
    fn a_new_model_is_told_with_its_grid() {
        let reply = reply(Effect::ResizesGrid, Value::Null, status(|_| {}));
        assert!(reply["model"]["grid"]["voxel_size"].is_number());
        assert!(reply.get("steps").is_none());
    }
}

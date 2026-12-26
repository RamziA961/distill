//! Edits to the open object's pipeline, carried out for the step commands. Edits to the
//! list of steps keep the step open in the editor and the previewed step on the same steps
//! as they move.

use bevy::{ecs::system::SystemParam, prelude::*};
use distill_bevy::{Pipeline, PipelineStep, ScriptSource, SdfData, SdfPipeline, StepScript};
use distill_core::Aabb;

use super::OpenObject;
use crate::{
    command::{Command, CommandError, Outcome},
    editor::{Editor, ModelTotals},
    operation,
    ready_made::{self, READY_MADE},
};

/// What a new step's script starts as.
pub const BLANK_SCRIPT: &str = "\
// `sdf` is run at each point `p` of the model, in model units, with the distance `d` the
// steps before gave it there, and returns the new distance. Parameters are `override`
// declarations with a default, such as `override amount: f32 = 0.1;`: change the default
// to change the step.

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d;
}
";

/// What the first step of an object with nothing in it starts as: a ball that fills half of
/// its work box, `side` model units a side.
fn first_shape_script(side: f32) -> String {
    format!(
        "\
// Adds a ball to what the steps before made. `distill::sdf` has other shapes to put in its
// place, such as `round_box`, and other ways to join them, such as `op_smooth_union`.

import distill::sdf::{{op_union, sphere}};

override radius: f32 = {:?};

fn sdf(p: vec3<f32>, d: f32) -> f32 {{
    return op_union(d, sphere(p, radius));
}}
",
        side / 4.0
    )
}

/// Carries out a step command on the open object's pipeline.
pub fn edit_steps(
    In(command): In<Command>,
    object: Option<Res<OpenObject>>,
    mut pipelines: ResMut<Assets<Pipeline>>,
    mut sources: ResMut<Assets<ScriptSource>>,
    mut targets: Query<&mut SdfPipeline>,
    mut editor: Option<ResMut<Editor>>,
    size: ModelSize,
) -> Result<Outcome, CommandError> {
    let object = object.ok_or_else(|| CommandError::new("No object is open."))?;
    let mut target = targets
        .get_mut(object.model)
        .map_err(|_| CommandError::new("The open object has no pipeline."))?;
    let pipeline = pipelines
        .get(&object.pipeline)
        .ok_or_else(|| CommandError::new("The pipeline has not loaded yet."))?;
    let count = pipeline.steps.len();
    let index = |step| existing(step, count);

    let edit = match command {
        Command::Preview { step } => {
            let step = step.map(index).transpose()?;
            if target.preview != step {
                target.preview = step;
            }
            return Ok(Outcome::Done);
        }
        Command::SetScript { step, script } => {
            let mut source = sources
                .get_mut(&script_of(&pipeline.steps, index(step)?)?.source)
                .ok_or_else(|| {
                    CommandError::new(format!("Step {step}'s script has not loaded."))
                })?;
            source.text = script;
            return Ok(Outcome::Done);
        }
        Command::AddStep {
            name,
            script,
            built_in,
            ready_made,
        } => {
            let mut step = match (script, built_in, ready_made) {
                (None, Some(operation), None) => {
                    PipelineStep::built_in(operation::from_client(operation))
                }
                (None, None, Some(name)) => {
                    let ready_made = ready_made::named(&name).ok_or_else(|| no_such_step(&name))?;
                    let bounds = size.of(&object).ok_or_else(|| {
                        CommandError::new("The model is still loading. Try again in a moment.")
                    })?;
                    let script = ScriptSource::new(ready_made.script_for(&bounds));
                    PipelineStep::new(sources.add(script)).named(ready_made.step_name())
                }
                (script, None, None) => {
                    let script = script.or_else(|| match object.box_size() {
                        Some(side) if count == 0 => Some(first_shape_script(side)),
                        _ => None,
                    });
                    let script = script.as_deref().unwrap_or(BLANK_SCRIPT);
                    new_step(&pipeline.steps, script, &mut sources)
                }
                _ => {
                    return Err(CommandError::new(
                        "Give one of `script`, `built_in` and `ready_made`.",
                    ));
                }
            };
            if let Some(name) = name {
                step.rename(name);
            }
            StepEdit::Add(step)
        }
        Command::RemoveStep { step } => StepEdit::Remove(index(step)?),
        Command::MoveStep { step, to } => StepEdit::Move(index(step)?, index(to)?),
        Command::SetEnabled { step, enabled } => StepEdit::SetEnabled(index(step)?, enabled),
        Command::RenameStep { step, name } => StepEdit::Rename(index(step)?, name),
        Command::SetValue { step, name, value } => {
            script_of(&pipeline.steps, index(step)?)?;
            StepEdit::SetValue(step, name, value)
        }
        _ => return Err(CommandError::new("Not a step command.")),
    };
    let outcome = match edit {
        StepEdit::Add(_) => Outcome::Step { step: count },
        _ => Outcome::Done,
    };

    let mut pipeline = pipelines.get_mut(&object.pipeline).expect("found above");
    let mut no_selection = 0;
    let mut preview = target.preview;
    StepList {
        steps: &mut pipeline.steps,
        selected: editor
            .as_deref_mut()
            .map_or(&mut no_selection, Editor::selected_mut),
        preview: &mut preview,
    }
    .apply(edit);
    if target.preview != preview {
        target.preview = preview;
    }
    Ok(outcome)
}

/// What tells how big the open model is.
#[derive(SystemParam)]
pub struct ModelSize<'w, 's> {
    totals: Option<Res<'w, ModelTotals>>,
    grids: Query<'w, 's, &'static SdfData>,
}

impl ModelSize<'_, '_> {
    /// The box around the solid of `object` as it was last measured, or, with none measured,
    /// what it is worked on in. `None` before there is either.
    fn of(&self, object: &OpenObject) -> Option<Aabb> {
        let measured = self.totals.as_ref().and_then(|totals| totals.totals);
        measured
            .and_then(|totals| totals.bounds)
            .or_else(|| {
                let half = Vec3::splat(object.box_size()? / 2.0);
                Some(Aabb::new(-half, half))
            })
            .or_else(|| Some(self.grids.get(object.model).ok()?.grid.bounds()))
    }
}

/// Why there is no ready-made step `name`, and which there are.
fn no_such_step(name: &str) -> CommandError {
    let names: Vec<&str> = READY_MADE.iter().map(|step| step.name).collect();
    CommandError::new(format!(
        "No ready-made step is called {name}: there are {}.",
        names.join(", ")
    ))
}

/// `step`, if it is one of a pipeline's `count` steps.
fn existing(step: usize, count: usize) -> Result<usize, CommandError> {
    if step < count {
        return Ok(step);
    }
    Err(CommandError::new(match count {
        0 => format!("There is no step {step}: the pipeline has no steps."),
        1 => format!("There is no step {step}: the pipeline's only step is 0."),
        _ => format!(
            "There is no step {step}: the pipeline's steps are 0 to {}.",
            count - 1
        ),
    }))
}

/// The script of step `step` of `steps`, refused if it runs none.
fn script_of(steps: &[PipelineStep], step: usize) -> Result<&StepScript, CommandError> {
    steps[step].script().ok_or_else(|| {
        CommandError::new(format!(
            "Step {step} is built in: it has no script or values."
        ))
    })
}

/// A new step to add after `steps`, running `script`, which is held in memory only. It is
/// numbered after the steps, skipping names already taken.
fn new_step(
    steps: &[PipelineStep],
    script: &str,
    sources: &mut Assets<ScriptSource>,
) -> PipelineStep {
    let taken = |name: &str| steps.iter().any(|step| step.name.as_deref() == Some(name));
    let name = (steps.len() + 1..)
        .map(|number| format!("step {number}"))
        .find(|name| !taken(name))
        .expect("some number is free");
    PipelineStep::new(sources.add(ScriptSource::new(script))).named(name)
}

/// One change to the steps, at steps that exist.
#[derive(Debug)]
enum StepEdit {
    /// Adds a step at the end and selects it.
    Add(PipelineStep),
    Remove(usize),
    /// Moves a step from one place to another, the steps between shifting along.
    Move(usize, usize),
    SetEnabled(usize, bool),
    /// Names a step, or clears its name when the name is blank.
    Rename(usize, String),
    /// Sets a parameter of a step's script, or puts it back to its default.
    SetValue(usize, String, Option<f64>),
}

/// The steps, which is open in the editor and which is previewed, if any.
struct StepList<'a> {
    steps: &'a mut Vec<PipelineStep>,
    selected: &'a mut usize,
    preview: &'a mut Option<usize>,
}

impl StepList<'_> {
    fn apply(&mut self, edit: StepEdit) {
        match edit {
            StepEdit::Add(step) => {
                self.steps.push(step);
                *self.selected = self.steps.len() - 1;
            }
            StepEdit::Remove(index) => {
                if index >= self.steps.len() {
                    return;
                }
                self.steps.remove(index);
                // The selected step stays open; if it was removed, the one after it opens.
                if *self.selected > index {
                    *self.selected -= 1;
                }
                *self.selected = (*self.selected).min(self.steps.len().saturating_sub(1));
                *self.preview = match *self.preview {
                    Some(preview) if preview == index => None,
                    Some(preview) if preview > index => Some(preview - 1),
                    preview => preview,
                };
            }
            StepEdit::Move(from, to) => {
                if from >= self.steps.len() || to >= self.steps.len() || from == to {
                    return;
                }
                let step = self.steps.remove(from);
                self.steps.insert(to, step);
                let follow = |at: &mut usize| {
                    *at = if *at == from {
                        to
                    } else if from < to && (from..=to).contains(at) {
                        *at - 1
                    } else if to < from && (to..from).contains(at) {
                        *at + 1
                    } else {
                        *at
                    };
                };
                follow(self.selected);
                if let Some(preview) = self.preview.as_mut() {
                    follow(preview);
                }
            }
            StepEdit::SetEnabled(index, enabled) => {
                if let Some(step) = self.steps.get_mut(index) {
                    step.enabled = enabled;
                }
            }
            StepEdit::Rename(index, name) => {
                if let Some(step) = self.steps.get_mut(index) {
                    step.rename(name);
                }
            }
            StepEdit::SetValue(index, name, value) => {
                if let Some(script) = self.steps.get_mut(index).and_then(PipelineStep::script_mut) {
                    script.values.retain(|(key, _)| *key != name);
                    script.values.extend(value.map(|value| (name, value)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::asset::{AssetId, Handle, uuid::Uuid};

    use distill_core::WorkBox;

    use super::*;

    /// A step told apart by `n`.
    fn step(n: u128) -> PipelineStep {
        PipelineStep::new(Handle::Uuid(Uuid::from_u128(n), Default::default()))
    }

    fn ids(steps: &[PipelineStep]) -> Vec<AssetId<ScriptSource>> {
        steps
            .iter()
            .map(|step| step.script().unwrap().source.id())
            .collect()
    }

    /// Applies `edit` to steps 1 to 4, with step `selected` open and `preview` previewed,
    /// giving the steps, the selected and the previewed step.
    fn edited(
        edit: StepEdit,
        mut selected: usize,
        mut preview: Option<usize>,
    ) -> (Vec<PipelineStep>, usize, Option<usize>) {
        let mut steps = (1..=4).map(step).collect();
        StepList {
            steps: &mut steps,
            selected: &mut selected,
            preview: &mut preview,
        }
        .apply(edit);
        (steps, selected, preview)
    }

    fn order(numbers: &[u128]) -> Vec<AssetId<ScriptSource>> {
        ids(&numbers.iter().copied().map(step).collect::<Vec<_>>())
    }

    #[test]
    fn an_added_step_goes_last_and_is_selected() {
        let (steps, selected, _) = edited(StepEdit::Add(step(5)), 0, None);
        assert_eq!(ids(&steps), order(&[1, 2, 3, 4, 5]));
        assert_eq!(selected, 4);
    }

    #[test]
    fn removing_a_step_keeps_the_selected_and_previewed_steps() {
        let (steps, selected, preview) = edited(StepEdit::Remove(1), 3, Some(2));
        assert_eq!(ids(&steps), order(&[1, 3, 4]));
        assert_eq!((selected, preview), (2, Some(1)));
    }

    #[test]
    fn removing_the_selected_step_opens_the_one_after_it() {
        let (_, selected, _) = edited(StepEdit::Remove(1), 1, None);
        assert_eq!(selected, 1);
        let (_, selected, _) = edited(StepEdit::Remove(3), 3, None);
        assert_eq!(selected, 2, "or the one before, if it was last");
    }

    #[test]
    fn removing_the_previewed_step_stops_previewing() {
        let (_, _, preview) = edited(StepEdit::Remove(2), 0, Some(2));
        assert_eq!(preview, None);
    }

    #[test]
    fn a_moved_step_keeps_its_selection_and_preview() {
        let (steps, selected, preview) = edited(StepEdit::Move(1, 2), 1, Some(2));
        assert_eq!(ids(&steps), order(&[1, 3, 2, 4]));
        assert_eq!((selected, preview), (2, Some(1)));
    }

    #[test]
    fn the_steps_between_shift_along_when_one_moves_far() {
        let (steps, selected, preview) = edited(StepEdit::Move(0, 3), 2, Some(0));
        assert_eq!(ids(&steps), order(&[2, 3, 4, 1]));
        assert_eq!((selected, preview), (1, Some(3)));
        let (steps, selected, _) = edited(StepEdit::Move(3, 0), 1, None);
        assert_eq!(ids(&steps), order(&[4, 1, 2, 3]));
        assert_eq!(selected, 2);
    }

    #[test]
    fn moving_past_either_end_changes_nothing() {
        let (steps, ..) = edited(StepEdit::Move(3, 4), 0, None);
        assert_eq!(ids(&steps), order(&[1, 2, 3, 4]));
    }

    #[test]
    fn steps_switch_off_and_on() {
        let (steps, ..) = edited(StepEdit::SetEnabled(2, false), 0, None);
        assert!(!steps[2].enabled);
        assert!(steps[1].enabled);
    }

    #[test]
    fn renaming_names_the_step() {
        let (steps, ..) = edited(StepEdit::Rename(1, "twist".into()), 0, None);
        assert_eq!(steps[1].name.as_deref(), Some("twist"));
        let (steps, ..) = edited(StepEdit::Rename(1, " ".into()), 0, None);
        assert_eq!(steps[1].name, None, "a blank name is cleared");
    }

    #[test]
    fn new_steps_are_blank_and_numbered() {
        let mut sources = Assets::<ScriptSource>::default();
        let first = new_step(&[], BLANK_SCRIPT, &mut sources);
        let second = new_step(std::slice::from_ref(&first), BLANK_SCRIPT, &mut sources);
        let script = &first.script().unwrap().source;
        assert_eq!(sources.get(script).unwrap().text, BLANK_SCRIPT);
        assert_eq!(first.name.as_deref(), Some("step 1"));
        assert_eq!(second.name.as_deref(), Some("step 2"));
    }

    #[test]
    fn a_new_step_skips_names_taken() {
        let mut sources = Assets::<ScriptSource>::default();
        let step = |name: &str| PipelineStep::new(Handle::default()).named(name);
        let new = new_step(
            &[step("step 2"), step("step 3")],
            BLANK_SCRIPT,
            &mut sources,
        );
        assert_eq!(new.name.as_deref(), Some("step 4"));
    }

    #[test]
    fn the_scripts_steps_start_with_compile() {
        distill_gpu::Script::compile(BLANK_SCRIPT).unwrap();
        for side in [WorkBox::SIDES.start(), &2.0, WorkBox::SIDES.end()] {
            distill_gpu::Script::compile(&first_shape_script(*side)).unwrap();
        }
    }
}

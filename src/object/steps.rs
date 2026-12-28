//! Changes the pipeline of the open object, for the step commands. When the list of steps
//! changes, the same step stays open in the editor, and the same step stays previewed, even if
//! they move.

use std::collections::BTreeMap;

use bevy::prelude::*;
use distill_bevy::{Pipeline, PipelineStep, ScriptSource, SdfPipeline, StepKind};
use distill_core::{ModelUnit, object::BuiltIn};
use distill_protocol::NewValue;

use super::{OpenObject, size::ModelSize};
use crate::{
    command::{Command, CommandError, Outcome},
    lengths,
    object::{
        operation,
        ready_made::{self, READY_MADE},
    },
    ui::editor::Editor,
};

/// The initial script of a new step.
pub const BLANK_SCRIPT: &str = "\
// `sdf` runs at each point `p` of the model, in model units. `d` is the distance at that
// point after the previous steps, and `sdf` returns the new distance.
//
// Parameters are `override` declarations with a default value, such as
// `override amount: f32 = 0.1;`. Change the default value to change the step.

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    return d;
}
";

/// The initial script of the first step in an empty object. This is a ball that fills half of
/// the work box, whose sides are `side` model units long.
fn first_shape_script(side: f32) -> String {
    format!(
        "\
// Adds a ball to the result of the previous steps. `distill::sdf` has other shapes that can
// replace it, such as `round_box`, and other ways to join them, such as `op_smooth_union`.

import distill::sdf::{{op_union, sphere}};

@unit(model)
override radius: f32 = {:?};

fn sdf(p: vec3<f32>, d: f32) -> f32 {{
    return op_union(d, sphere(p, radius));
}}
",
        side / 4.0
    )
}

/// Carries out a step command on the pipeline of the open object.
pub fn edit_steps(
    In(command): In<Command>,
    object: Option<Res<OpenObject>>,
    mut pipelines: ResMut<Assets<Pipeline>>,
    mut sources: ResMut<Assets<ScriptSource>>,
    mut targets: Query<&mut SdfPipeline>,
    mut editor: Option<ResMut<Editor>>,
    mut size: ModelSize,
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
                .get_mut(script_of(&pipeline.steps, index(step)?)?)
                .ok_or_else(|| not_loaded(step))?;
            source.text = script;
            return Ok(Outcome::Done);
        }
        Command::SetValue { values } => {
            let changed = set_values(&values, &pipeline.steps, object.model_unit, &mut sources)?;
            if !changed.is_empty() {
                let mut pipeline = pipelines.get_mut(&object.pipeline).expect("found above");
                for (step, built_in) in changed {
                    pipeline.steps[step].kind = StepKind::BuiltIn(built_in);
                }
            }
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
                    let extent = size.of(&object, &pipeline.steps)?;
                    let script = ScriptSource::new(ready_made.script_for(&extent));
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

/// Writes `values` into the scripts of `steps`. If one of them is refused, none are written.
/// Returns the built-in steps that the values change, with the new values.
fn set_values(
    values: &[NewValue],
    steps: &[PipelineStep],
    model_unit: Option<ModelUnit>,
    sources: &mut Assets<ScriptSource>,
) -> Result<BTreeMap<usize, BuiltIn>, CommandError> {
    let refused = |step: usize, error: &dyn std::fmt::Display| {
        let none = match values.len() {
            1 => "",
            _ => " None of the values was set.",
        };
        CommandError::new(format!("Step {step}: {error}.{none}"))
    };
    let mut texts = BTreeMap::new();
    let mut changed = BTreeMap::new();
    for NewValue {
        step,
        name,
        value,
        unit,
    } in values
    {
        if value.is_none() && unit.is_none() {
            let error = format!("`{name}` needs a `value`, a `unit` or both");
            return Err(refused(*step, &error));
        }
        let script = match &steps[existing(*step, steps.len())?].kind {
            StepKind::Script(script) => script,
            StepKind::BuiltIn(built_in) => {
                let (Some(value), None) = (value, unit) else {
                    return Err(refused(*step, &format!("`{name}` has no unit")));
                };
                let new = changed.entry(*step).or_insert_with(|| built_in.clone());
                new.set(name, *value).map_err(|e| refused(*step, &e))?;
                continue;
            }
        };
        let text = match texts.get(&script.id()) {
            Some(text) => text,
            None => match sources.get(script) {
                Some(source) => &source.text,
                None => return Err(not_loaded(*step)),
            },
        };
        let set = || {
            let text = match unit.map(lengths::value_unit_from_client) {
                Some(unit) => distill_gpu::set_unit(text, name, unit, model_unit)?,
                None => text.clone(),
            };
            match *value {
                Some(value) => distill_gpu::set_value(&text, name, value),
                None => Ok(text),
            }
        };
        let text = set().map_err(|e| refused(*step, &e))?;
        texts.insert(script.id(), text);
    }
    for (script, text) in texts {
        if let Some(mut source) = sources.get_mut(script)
            && source.text != text
        {
            source.text = text;
        }
    }
    changed.retain(|step, new| !matches!(&steps[*step].kind, StepKind::BuiltIn(old) if old == new));
    Ok(changed)
}

fn not_loaded(step: usize) -> CommandError {
    CommandError::new(format!("Step {step}'s script has not loaded."))
}

/// Says that there is no ready-made step `name`, and which ones there are.
fn no_such_step(name: &str) -> CommandError {
    let names: Vec<&str> = READY_MADE.iter().map(|step| step.name).collect();
    CommandError::new(format!(
        "No ready-made step is called {name}: there are {}.",
        names.join(", ")
    ))
}

/// Returns `step` if a pipeline with `count` steps has it.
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

/// The script of the step number `step` of `steps`. Fails if the step does not run one.
fn script_of(steps: &[PipelineStep], step: usize) -> Result<&Handle<ScriptSource>, CommandError> {
    steps[step]
        .script()
        .ok_or_else(|| CommandError::new(format!("Step {step} is built in: it has no script.")))
}

/// A new step to add after `steps`, which runs `script`. The script only exists in memory. The
/// step gets the next number, skipping names that are already taken.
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

/// A single change to the steps. The steps that it refers to must exist.
#[derive(Debug)]
enum StepEdit {
    /// Adds a step at the end and selects it.
    Add(PipelineStep),
    Remove(usize),
    /// Moves a step from one position to another. The steps in between shift by one.
    Move(usize, usize),
    SetEnabled(usize, bool),
    /// Names a step, or removes its name if the new one is blank.
    Rename(usize, String),
}

/// The steps, the one that is open in the editor, and the one that is previewed, if any.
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
                // The selected step stays open. If it was removed, the one after it is opened.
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
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::asset::{AssetId, Handle, uuid::Uuid};

    use distill_core::WorkBox;
    use distill_protocol::{LengthUnit, ValueUnit};

    use super::*;

    /// A step that can be identified by `n`.
    fn step(n: u128) -> PipelineStep {
        PipelineStep::new(Handle::Uuid(Uuid::from_u128(n), Default::default()))
    }

    fn ids(steps: &[PipelineStep]) -> Vec<AssetId<ScriptSource>> {
        steps
            .iter()
            .map(|step| step.script().unwrap().id())
            .collect()
    }

    /// Applies `edit` to steps 1 to 4, while the step `selected` is open and `preview` is
    /// previewed. Returns the steps, and which are then selected and previewed.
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
    fn several_values_are_set_together_or_not_at_all() {
        let mut sources = Assets::<ScriptSource>::default();
        let text = "override a: f32 = 1.0; override b: f32 = a * 2.0; override c: u32 = 1u;";
        let steps = [0, 1].map(|_| new_step(&[], text, &mut sources));
        let mut set = |values: &[(usize, &str, f64)]| {
            let values: Vec<_> = values
                .iter()
                .map(|&(step, name, value)| NewValue {
                    step,
                    name: name.into(),
                    value: Some(value),
                    unit: None,
                })
                .collect();
            let result = set_values(&values, &steps, None, &mut sources).map(|_| ());
            let texts = steps.each_ref().map(|step| {
                let source = sources.get(step.script().unwrap());
                source.unwrap().text.clone()
            });
            (result, texts)
        };
        for (refused, says) in [
            ((1, "b", 1.0), "`a * 2.0`"),
            ((1, "c", 0.5), "u32"),
            ((1, "d", 0.5), "named `d`"),
            ((2, "a", 0.5), "no step 2"),
        ] {
            let (result, texts) = set(&[(0, "a", 3.0), refused]);
            let error = result.unwrap_err().to_string();
            assert!(error.contains(says), "{error}");
            assert_eq!(texts, [text, text]);
        }
        let (result, texts) = set(&[(0, "a", 3.0), (0, "c", 2.0), (1, "c", 4.0)]);
        result.unwrap();
        assert_eq!(
            texts,
            [
                text.replace("1.0", "3.0").replace("1u", "2u"),
                text.replace("1u", "4u")
            ]
        );
    }

    #[test]
    fn a_value_can_be_given_with_its_unit() {
        let mut sources = Assets::<ScriptSource>::default();
        let text = "@unit(model) override a: f32 = 1.0;\noverride b: f32 = 1.0;";
        let steps = [new_step(&[], text, &mut sources)];
        let mut set = |name: &str, value, unit| {
            let value = NewValue {
                step: 0,
                name: name.into(),
                value,
                unit,
            };
            let result = set_values(&[value], &steps, None, &mut sources).map(|_| ());
            let source = sources.get(steps[0].script().unwrap());
            (result, source.unwrap().text.clone())
        };
        let unit = |unit| Some(ValueUnit::Real(unit));
        for (name, value, unit, says) in [
            ("b", Some(2.5), unit(LengthUnit::Millimetres), "no unit"),
            ("a", None, None, "needs a `value`"),
        ] {
            let (refused, unchanged) = set(name, value, unit);
            let error = refused.unwrap_err().to_string();
            assert!(error.contains(says), "{error}");
            assert_eq!(unchanged, text);
        }
        let (result, changed) = set("a", Some(2.5), unit(LengthUnit::Millimetres));
        result.unwrap();
        assert!(
            changed.starts_with("@unit(mm) override a: f32 = 2.5;"),
            "{changed}"
        );
        let (result, converted) = set("a", None, unit(LengthUnit::Centimetres));
        result.unwrap();
        assert!(
            converted.starts_with("@unit(cm) override a: f32 = 0.25;"),
            "{converted}"
        );
    }

    #[test]
    fn values_of_built_in_steps_are_set_with_the_others_or_not_at_all() {
        let mut sources = Assets::<ScriptSource>::default();
        let text = "override a: f32 = 1.0;";
        let crumbs = PipelineStep::built_in(distill_core::object::Operation::RemoveCrumbs);
        let steps = [new_step(&[], text, &mut sources), crumbs];
        let mut set = |a: f64, percent: f64, name: &str| {
            let values = [(0, "a", a), (1, name, percent)].map(|(step, name, value)| NewValue {
                step,
                name: name.into(),
                value: Some(value),
                unit: None,
            });
            let result = set_values(&values, &steps, None, &mut sources);
            let source = sources.get(steps[0].script().unwrap());
            (result, source.unwrap().text.clone())
        };
        for (percent, name, says) in [
            (101.0, "percent", "from 0 to 100"),
            (1.0, "amount", "no value named `amount`"),
        ] {
            let (result, script) = set(2.0, percent, name);
            let error = result.unwrap_err().to_string();
            assert!(error.contains(says), "{error}");
            assert_eq!(script, text);
        }
        let (result, script) = set(2.0, 5.0, "percent");
        assert_eq!(result.unwrap()[&1].value("percent"), Some(5.0));
        assert_eq!(script, text.replace("1.0", "2.0"));
        let (result, _) = set(2.0, 1.0, "percent");
        assert!(result.unwrap().is_empty(), "it is 1 already");
    }

    #[test]
    fn new_steps_are_blank_and_numbered() {
        let mut sources = Assets::<ScriptSource>::default();
        let first = new_step(&[], BLANK_SCRIPT, &mut sources);
        let second = new_step(std::slice::from_ref(&first), BLANK_SCRIPT, &mut sources);
        let script = first.script().unwrap();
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

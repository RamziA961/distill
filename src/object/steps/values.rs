//! Sets the values of parameters, in the scripts of steps, in built-in steps and in the modules that
//! the steps share.

use std::collections::BTreeMap;

use bevy::prelude::*;
use distill_bevy::{PipelineStep, ScriptSource, StepKind};
use distill_core::{ModelUnit, object::BuiltIn};
use distill_gpu::Modules;
use distill_protocol::NewValue;

use super::{OpenSteps, existing, not_loaded};
use crate::{error::UserError, lengths, object::modules::no_such_module};

/// Sets `values` of the steps and the modules. If one of them is refused, none are set.
pub fn set_values(In(values): In<Vec<NewValue>>, mut open: OpenSteps) -> Result<(), UserError> {
    let opened = open.opened()?;
    let (pipeline, modules) = (
        opened.object.pipeline.clone(),
        opened.object.modules().clone(),
    );
    let changed = changed_by(
        &values,
        opened.steps,
        opened.modules,
        opened.compiled.unwrap_or(&default()),
        opened.object.model_unit,
        opened.sources,
    )?;
    // Only touch what changes, because that makes steps run again.
    for (script, text) in changed.scripts {
        if let Some(mut source) = open.sources.get_mut(script) {
            source.text = text;
        }
    }
    if !changed.built_in.is_empty()
        && let Some(mut pipeline) = open.pipelines.get_mut(&pipeline)
    {
        for (step, built_in) in changed.built_in {
            pipeline.steps[step].kind = StepKind::BuiltIn(built_in);
        }
    }
    if !changed.modules.is_empty()
        && let Some(mut modules) = open.modules.get_mut(&modules)
    {
        modules.0.extend(changed.modules);
    }
    Ok(())
}

/// What new values change.
#[derive(Debug, Default)]
struct Changed {
    /// The new texts of the scripts that change.
    scripts: BTreeMap<AssetId<ScriptSource>, String>,
    /// The built-in steps that change, with their new values.
    built_in: BTreeMap<usize, BuiltIn>,
    /// The new texts of the modules that change.
    modules: BTreeMap<String, String>,
}

/// Works out what `values` change in `steps` and in `modules`, which are also given as `compiled`.
/// Fails if one of them is refused.
fn changed_by(
    values: &[NewValue],
    steps: &[PipelineStep],
    modules: &BTreeMap<String, String>,
    compiled: &Modules,
    model_unit: Option<ModelUnit>,
    sources: &Assets<ScriptSource>,
) -> Result<Changed, UserError> {
    let mut changed = Changed::default();
    for new in values {
        let NewValue {
            step,
            module,
            name,
            value,
            unit,
        } = new;
        let refused = |error: &dyn std::fmt::Display| {
            let none = match values.len() {
                1 => "",
                _ => " None of the values was set.",
            };
            let place = match (step, module) {
                (Some(step), _) => format!("Step {step}"),
                (None, Some(module)) => format!("Module {module}"),
                (None, None) => format!("The value of `{name}`"),
            };
            UserError::new(format!("{place}: {error}.{none}"))
        };
        if value.is_none() && unit.is_none() {
            return Err(refused(&format!(
                "`{name}` needs a `value`, a `unit` or both"
            )));
        }
        let text = match (*step, module) {
            (Some(step), None) => match &steps[existing(step, steps.len())?].kind {
                StepKind::Script(script) => {
                    let source = sources.get(script).ok_or_else(|| not_loaded(step))?;
                    let text = changed.scripts.entry(script.id());
                    text.or_insert_with(|| source.text.clone())
                }
                StepKind::BuiltIn(built_in) => {
                    let (Some(value), None) = (value, unit) else {
                        return Err(refused(&format!("`{name}` has no unit")));
                    };
                    let new = changed.built_in.entry(step);
                    let new = new.or_insert_with(|| built_in.clone());
                    new.set(name, *value).map_err(|e| refused(&e))?;
                    continue;
                }
            },
            (None, Some(module)) => {
                let now = modules.get(module);
                let now = now.ok_or_else(|| no_such_module(module, modules))?;
                let text = changed.modules.entry(module.clone());
                text.or_insert_with(|| now.clone())
            }
            _ => return Err(refused(&"give either its `step` or its `module`")),
        };
        let set = || {
            let text = match unit.map(lengths::value_unit_from_client) {
                Some(unit) => distill_gpu::set_unit(text, name, unit, model_unit)?,
                None => text.clone(),
            };
            match *value {
                Some(value) => {
                    distill_gpu::set_value(&text, compiled, module.as_deref(), name, value)
                }
                None => Ok(text),
            }
        };
        *text = set().map_err(|e| refused(&e))?;
    }
    // Leave out what stays as it is.
    changed.scripts.retain(|script, text| {
        let now = sources.get(*script);
        now.is_some_and(|source| source.text != *text)
    });
    changed
        .modules
        .retain(|name, text| modules.get(name) != Some(text));
    changed
        .built_in
        .retain(|step, new| !matches!(&steps[*step].kind, StepKind::BuiltIn(old) if old == new));
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use distill_protocol::{LengthUnit, ValueUnit};

    use super::{super::new_step, *};

    #[test]
    fn several_values_are_set_together_or_not_at_all() {
        let mut sources = Assets::<ScriptSource>::default();
        let text = "override a: f32 = 1.0; override b: f32 = a * 2.0; override c: u32 = 1u;";
        let steps = [0, 1].map(|_| new_step(&[], ScriptSource::new(text), &mut sources));
        let set = |values: &[(usize, &str, f64)]| {
            let values: Vec<_> = values
                .iter()
                .map(|&(step, name, value)| NewValue {
                    step: Some(step),
                    module: None,
                    name: name.into(),
                    value: Some(value),
                    unit: None,
                })
                .collect();
            changed_by(
                &values,
                &steps,
                &BTreeMap::new(),
                &default(),
                None,
                &sources,
            )
        };
        for (refused, says) in [
            ((1, "b", 1.0), "`a * 2.0`"),
            ((1, "c", 0.5), "u32"),
            ((1, "d", 0.5), "named `d`"),
            ((2, "a", 0.5), "no step 2"),
        ] {
            let error = set(&[(0, "a", 3.0), refused]).unwrap_err().to_string();
            assert!(error.contains(says), "{error}");
        }
        let changed = set(&[(0, "a", 3.0), (0, "c", 2.0), (1, "c", 4.0)]).unwrap();
        let scripts = steps.each_ref().map(|step| step.script().unwrap().id());
        assert_eq!(
            scripts.map(|script| changed.scripts[&script].clone()),
            [
                text.replace("1.0", "3.0").replace("1u", "2u"),
                text.replace("1u", "4u")
            ]
        );
        let same = set(&[(0, "a", 1.0)]).unwrap();
        assert!(same.scripts.is_empty(), "it is 1 already");
    }

    #[test]
    fn a_value_can_be_given_with_its_unit() {
        let mut sources = Assets::<ScriptSource>::default();
        let text = "@unit(model) override a: f32 = 1.0;\noverride b: f32 = 1.0;";
        let steps = [new_step(&[], ScriptSource::new(text), &mut sources)];
        let mut set = |name: &str, value, unit| {
            let value = NewValue {
                step: Some(0),
                module: None,
                name: name.into(),
                value,
                unit,
            };
            let changed = changed_by(
                &[value],
                &steps,
                &BTreeMap::new(),
                &default(),
                None,
                &sources,
            )?;
            let script = steps[0].script().unwrap();
            let text = changed.scripts[&script.id()].clone();
            sources.get_mut(script).unwrap().text.clone_from(&text);
            Ok::<_, UserError>(text)
        };
        let unit = |unit| Some(ValueUnit::Real(unit));
        for (name, value, unit, says) in [
            ("b", Some(2.5), unit(LengthUnit::Millimetres), "no unit"),
            ("a", None, None, "needs a `value`"),
        ] {
            let error = set(name, value, unit).unwrap_err().to_string();
            assert!(error.contains(says), "{error}");
        }
        let changed = set("a", Some(2.5), unit(LengthUnit::Millimetres)).unwrap();
        assert!(
            changed.starts_with("@unit(mm) override a: f32 = 2.5;"),
            "{changed}"
        );
        let converted = set("a", None, unit(LengthUnit::Centimetres)).unwrap();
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
        let steps = [new_step(&[], ScriptSource::new(text), &mut sources), crumbs];
        let set = |a: f64, percent: f64, name: &str| {
            let values = [(0, "a", a), (1, name, percent)].map(|(step, name, value)| NewValue {
                step: Some(step),
                module: None,
                name: name.into(),
                value: Some(value),
                unit: None,
            });
            changed_by(
                &values,
                &steps,
                &BTreeMap::new(),
                &default(),
                None,
                &sources,
            )
        };
        for (percent, name, says) in [
            (101.0, "percent", "from 0 to 100"),
            (1.0, "amount", "no value named `amount`"),
        ] {
            let error = set(2.0, percent, name).unwrap_err().to_string();
            assert!(error.contains(says), "{error}");
        }
        let changed = set(2.0, 5.0, "percent").unwrap();
        assert_eq!(changed.built_in[&1].value("percent"), Some(5.0));
        let script = steps[0].script().unwrap().id();
        assert_eq!(changed.scripts[&script], text.replace("1.0", "2.0"));
        let same = set(2.0, 1.0, "percent").unwrap();
        assert!(same.built_in.is_empty(), "it is 1 already");
    }

    #[test]
    fn values_of_modules_are_set_with_the_others_or_not_at_all() {
        let mut sources = Assets::<ScriptSource>::default();
        let text = "override a: f32 = 1.0;";
        let steps = [new_step(&[], ScriptSource::new(text), &mut sources)];
        let modules = BTreeMap::from([("wheel".to_string(), text.to_string())]);
        let value = |step, module: Option<&str>, value| NewValue {
            step,
            module: module.map(str::to_string),
            name: "a".into(),
            value: Some(value),
            unit: None,
        };
        let of_step = value(Some(0), None, 2.0);
        for (refused, says) in [
            (value(None, Some("whel"), 3.0), "there are wheel"),
            (value(None, None, 3.0), "`step` or its `module`"),
            (value(Some(0), Some("wheel"), 3.0), "`step` or its `module`"),
        ] {
            let values = [of_step.clone(), refused];
            let error =
                changed_by(&values, &steps, &modules, &default(), None, &sources).unwrap_err();
            assert!(error.to_string().contains(says), "{error}");
        }
        let values = [of_step, value(None, Some("wheel"), 3.0)];
        let changed = changed_by(&values, &steps, &modules, &default(), None, &sources).unwrap();
        assert_eq!(changed.modules["wheel"], text.replace("1.0", "3.0"));
        let script = steps[0].script().unwrap().id();
        assert_eq!(changed.scripts[&script], text.replace("1.0", "2.0"));
        let same = [value(None, Some("wheel"), 1.0)];
        let changed = changed_by(&same, &steps, &modules, &default(), None, &sources).unwrap();
        assert!(changed.modules.is_empty(), "it is 1 already");
    }
}

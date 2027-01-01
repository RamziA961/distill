//! Changes the modules of the open object, which are texts of parameters and functions that its
//! steps share. A step that uses a module runs again when the module changes, because scripts are
//! compiled again with it.

use std::collections::BTreeMap;

use bevy::prelude::*;
use distill_bevy::PipelineStep;

use super::{OpenSteps, Opened, not_loaded};
use crate::error::UserError;

/// The initial text of a new module.
const BLANK_MODULE: &str = "\
// The steps of this object can share what is declared here. They import it by the name of the
// module: for one called `wheel`, with `import object::wheel::size;`.
//
// Functions are declared in the same way as in a step, but a module has no `sdf`.

override size: f32 = 1.0;
";

/// Adds a module and shows it. It is called `name`, or by a free name such as `module_1`, and has the
/// text `text`, or [`BLANK_MODULE`]. Returns its name.
pub fn add_module(
    In((name, text)): In<(Option<String>, Option<String>)>,
    mut open: OpenSteps,
) -> Result<String, UserError> {
    let opened = open.opened()?;
    let name = match name {
        Some(name) => {
            let refused = |why: &dyn std::fmt::Display| {
                UserError::new(format!("The module was not added: {why}."))
            };
            check_new_name(&name, opened.modules).map_err(|why| refused(&why))?;
            name
        }
        None => free_name(&opened),
    };
    let text = text.unwrap_or_else(|| BLANK_MODULE.to_string());
    open.change_modules(|modules| modules.insert(name.clone(), text));
    if let Some(editing) = &mut open.editing {
        editing.select_module(name.clone());
    }
    Ok(name)
}

/// Replaces the text of the module `name`.
pub fn set_module(
    In((name, text)): In<(String, String)>,
    mut open: OpenSteps,
) -> Result<(), UserError> {
    existing(&name, open.opened()?.modules)?;
    open.change_modules(|modules| modules.insert(name, text));
    Ok(())
}

/// Removes the module `name`.
pub fn remove_module(In(name): In<String>, mut open: OpenSteps) -> Result<(), UserError> {
    existing(&name, open.opened()?.modules)?;
    open.change_modules(|modules| modules.remove(&name));
    Ok(())
}

/// Renames the module `from` to `to`, also where the steps and the other modules import it. If one of
/// them cannot be read, nothing changes.
pub fn rename_module(
    In((from, to)): In<(String, String)>,
    mut open: OpenSteps,
) -> Result<(), UserError> {
    let refused =
        |why: &dyn std::fmt::Display| UserError::new(format!("`{from}` was not renamed: {why}."));
    let opened = open.opened()?;
    existing(&from, opened.modules)?;
    if from == to {
        return Ok(());
    }
    check_new_name(&to, opened.modules).map_err(|why| refused(&why))?;
    let renamed = |text: &str, of: &dyn std::fmt::Display| {
        distill_script::with_module_renamed(text, &from, &to).ok_or_else(|| {
            refused(&format!(
                "{of} mentions it and has a syntax error, so fix that first"
            ))
        })
    };

    let mut modules = BTreeMap::new();
    for (name, text) in opened.modules {
        let text = renamed(text, &format!("module `{name}`"))?;
        let name = if *name == from { &to } else { name };
        modules.insert(name.clone(), text);
    }
    let mut scripts = Vec::new();
    for (index, step) in opened.steps.iter().enumerate() {
        let Some(script) = step.script() else {
            continue;
        };
        let source = opened.sources.get(script);
        let now = &source.ok_or_else(|| not_loaded(index))?.text;
        let of = match &step.name {
            Some(name) => format!("step `{name}`"),
            None => format!("step {index}"),
        };
        let text = renamed(now, &of)?;
        // Only touch what changes, because that makes steps run again.
        if text != *now {
            scripts.push((script.id(), text));
        }
    }

    open.change_modules(|all| *all = modules);
    for (script, text) in scripts {
        if let Some(mut source) = open.sources.get_mut(script) {
            source.text = text;
        }
    }
    if let Some(editing) = &mut open.editing {
        editing.module_renamed(&from, &to);
    }
    Ok(())
}

impl OpenSteps<'_, '_> {
    /// Changes the modules of the open object. The steps are then compiled again.
    fn change_modules<T>(&mut self, change: impl FnOnce(&mut BTreeMap<String, String>) -> T) {
        if let Some(object) = self.object.as_deref()
            && let Some(mut modules) = self.modules.get_mut(object.modules())
        {
            change(&mut modules.0);
        }
    }
}

/// A name for a new module, such as `module_1`. Nothing in the object has it, not even a script that
/// imports from a module that was removed, because that script would then use the new one.
fn free_name(opened: &Opened) -> String {
    let scripts = opened.steps.iter().filter_map(PipelineStep::script);
    let scripts = scripts.filter_map(|script| opened.sources.get(script));
    let texts: Vec<&String> = (scripts.map(|script| &script.text))
        .chain(opened.modules.values())
        .collect();
    let mut names = (1..).map(|number| format!("module_{number}"));
    let free = names.find(|name| {
        !opened.modules.contains_key(name) && !texts.iter().any(|text| text.contains(name))
    });
    free.expect("there is always another number")
}

/// Fails with the reason if a module cannot be called `name`, or if one of `modules` is already.
fn check_new_name(name: &str, modules: &BTreeMap<String, String>) -> Result<(), String> {
    distill_script::check_module_name(name).map_err(|error| error.to_string())?;
    match modules.contains_key(name) {
        true => Err(format!("there is already a module `{name}`")),
        false => Ok(()),
    }
}

/// The text of the one of `modules` that is called `name`. If there is none, fails with the names of
/// those that there are.
pub(super) fn existing<'a>(
    name: &str,
    modules: &'a BTreeMap<String, String>,
) -> Result<&'a String, UserError> {
    modules.get(name).ok_or_else(|| {
        let names: Vec<&str> = modules.keys().map(String::as_str).collect();
        UserError::new(match names[..] {
            [] => format!("There is no module `{name}`: the object has none."),
            _ => format!(
                "There is no module `{name}`: there are {}.",
                names.join(", ")
            ),
        })
    })
}

//! Renames a module, together with everything that imports it.

use std::collections::BTreeMap;

use bevy::prelude::*;

use super::OpenSteps;
use crate::{error::UserError, object::modules::no_such_module};

/// Renames the module `from` to `to`, also where the steps and the other modules import it. If one of
/// them cannot be read, nothing changes.
pub fn rename_module(
    In((from, to)): In<(String, String)>,
    mut open: OpenSteps,
) -> Result<(), UserError> {
    let refused =
        |why: &dyn std::fmt::Display| UserError::new(format!("`{from}` was not renamed: {why}."));
    let opened = open.opened()?;
    if !opened.modules.contains_key(&from) {
        return Err(no_such_module(&from, opened.modules));
    }
    if from == to {
        return Ok(());
    }
    distill_gpu::check_module_name(&to).map_err(|error| refused(&error))?;
    if opened.modules.contains_key(&to) {
        return Err(refused(&format!("there is already a module `{to}`")));
    }
    let renamed = |text: &str, of: &dyn std::fmt::Display| {
        distill_gpu::with_module_renamed(text, &from, &to).ok_or_else(|| {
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
        let now = &source.ok_or_else(|| super::not_loaded(index))?.text;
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

    let all = opened.object.modules().clone();
    if let Some(mut all) = open.modules.get_mut(&all) {
        all.0 = modules;
    }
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

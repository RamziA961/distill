//! Changes the modules of the open object, which are texts of parameters and functions that its
//! steps share. A step that uses a module runs again when the module changes, because scripts are
//! compiled again with it.

use std::collections::BTreeMap;

use bevy::{asset::AssetMut, prelude::*};
use distill_bevy::ScriptModules;

use super::OpenObject;
use crate::error::UserError;

/// Adds the module `name`, or replaces its text.
pub fn set_module(
    In((name, text)): In<(String, String)>,
    object: Option<Res<OpenObject>>,
    mut modules: ResMut<Assets<ScriptModules>>,
) -> Result<(), UserError> {
    distill_gpu::check_module_name(&name)
        .map_err(|error| UserError::new(format!("The module was not set: {error}.")))?;
    opened(object.as_deref(), &mut modules)?
        .0
        .insert(name, text);
    Ok(())
}

/// Removes the module `name`.
pub fn remove_module(
    In(name): In<String>,
    object: Option<Res<OpenObject>>,
    mut modules: ResMut<Assets<ScriptModules>>,
) -> Result<(), UserError> {
    let mut modules = opened(object.as_deref(), &mut modules)?;
    if !modules.0.contains_key(&name) {
        return Err(no_such_module(&name, &modules.0));
    }
    modules.0.remove(&name);
    Ok(())
}

/// The modules of the open object. The steps are compiled again if they are changed.
fn opened<'a>(
    object: Option<&OpenObject>,
    modules: &'a mut Assets<ScriptModules>,
) -> Result<AssetMut<'a, ScriptModules>, UserError> {
    let object = object.ok_or_else(|| UserError::new("No object is open."))?;
    let modules = modules.get_mut(object.modules());
    modules.ok_or_else(|| UserError::new("The modules have not loaded yet."))
}

/// Says that `modules` has no module `name`, and which ones there are.
pub fn no_such_module(name: &str, modules: &BTreeMap<String, String>) -> UserError {
    let names: Vec<&str> = modules.keys().map(String::as_str).collect();
    UserError::new(match names[..] {
        [] => format!("There is no module `{name}`: the object has none."),
        _ => format!(
            "There is no module `{name}`: there are {}.",
            names.join(", ")
        ),
    })
}

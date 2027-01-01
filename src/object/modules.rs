//! Changes the modules of the open object, which are texts of parameters and functions that its
//! steps share. A step that uses a module runs again when the module changes, because scripts are
//! compiled again with it.

use std::collections::BTreeMap;

use bevy::{asset::AssetMut, prelude::*};
use distill_bevy::ScriptModules;

use super::{Editing, OpenObject};
use crate::error::UserError;

/// The initial text of a new module.
pub const BLANK_MODULE: &str = "\
// The steps of this object can share what is declared here. They import it by the name of the
// module: for one called `wheel`, with `import object::wheel::size;`.
//
// Functions are declared in the same way as in a step, but a module has no `sdf`.

override size: f32 = 1.0;
";

/// A name for a new module, such as `module_1`, that is not `taken`.
pub fn free_module_name(taken: impl Fn(&str) -> bool) -> String {
    let names = (1..).map(|number| format!("module_{number}"));
    let mut free = names.filter(|name| !taken(name));
    free.next().expect("there is always another number")
}

/// Adds the module `name` and selects it, or replaces the text of the one that there is.
pub fn set_module(
    In((name, text)): In<(String, String)>,
    object: Option<Res<OpenObject>>,
    mut modules: ResMut<Assets<ScriptModules>>,
    editing: Option<ResMut<Editing>>,
) -> Result<(), UserError> {
    distill_gpu::check_module_name(&name)
        .map_err(|error| UserError::new(format!("The module was not set: {error}.")))?;
    let mut modules = opened(object.as_deref(), &mut modules)?;
    let is_new = modules.0.insert(name.clone(), text).is_none();
    // This does not exist without a window.
    if let Some(mut editing) = editing.filter(|_| is_new) {
        editing.select_module(name);
    }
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

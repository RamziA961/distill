//! The object's modules in the pipeline panel: the list of them, the one that is selected, and the
//! values that the selected step uses of them.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_bevy::ScriptSource;
use distill_protocol::Command;
use distill_script::Parameter;

use super::{
    Actions, Model, Selection,
    row::Row,
    values::{Owner, values},
};
use crate::{
    object::Editing,
    ui::{
        editor::text_field::text_field,
        theme::{self, Divider, Icon},
    },
};

/// Lists the modules above the steps. If the object has none, nothing is shown.
pub(super) fn list(ui: &mut egui::Ui, editing: &Editing, model: &Model, actions: &mut Actions) {
    let Some(modules) = model.modules().filter(|modules| !modules.is_empty()) else {
        return;
    };
    ui.add(Divider::new("Modules"))
        .on_hover_text("Values and functions that several steps share");
    let shown = model.selected_module(editing);
    let compiled = model.compiled_modules();
    for name in modules.keys() {
        let selected = shown == Some(name);
        let used = shown.filter(|shown| model.module_uses(name, shown));
        let error = compiled.and_then(|compiled| compiled.error(name));
        let row = Row::new(label(name))
            .failed(error.is_some())
            .selected(selected)
            .using(used);
        let row = ui
            .add(row)
            .on_hover_text("Show this module below, and its text");
        if row.clicked() && !selected {
            actions.select = Some(Selection::Module(name.clone()));
        }
    }
    ui.add(Divider::new("Steps"));
}

/// How the module `name` is written in the panel.
fn label(name: &str) -> String {
    format!("{} {name}", Icon::Module.glyph())
}

/// Shows the module `name`, whose text is `text`: a field to rename it, a button to remove it, what
/// is wrong with it, and its values. What uses it is highlighted in the lists.
pub(super) fn module(
    ui: &mut egui::Ui,
    name: &str,
    text: &str,
    model: &Model,
    actions: &mut Actions,
) {
    let row = egui::Layout::right_to_left(egui::Align::Center);
    let row = ui.horizontal(|ui| {
        let fields = ui.with_layout(row, |ui| {
            let remove = ui.add(egui::Button::new(Icon::Remove.glyph()).small());
            let remove = remove.on_hover_text("Remove this module").clicked();
            (remove, name_field(ui, name))
        });
        fields.inner
    });
    let (remove, to) = row.inner;
    let compiled = model.compiled_modules();
    if let Some(error) = compiled.and_then(|compiled| compiled.error(name)) {
        ui.colored_label(theme::ERROR.color, error.to_string());
    }
    module_values(
        ui,
        name,
        &model.module_parameters(name, text),
        model,
        actions,
    );
    // These come last, because the click that leaves the field can also change a value, which goes to
    // the module by its old name.
    let name = name.to_string();
    if remove {
        actions.commands.push(Command::RemoveModule { name });
    } else if let Some(to) = to {
        actions.commands.push(Command::RenameModule { name, to });
    }
}

/// A field with the `name` of a module. Returns the name that was typed once the user presses Enter or
/// leaves the field. Until then it may be half a name, which scripts could not import.
fn name_field(ui: &mut egui::Ui, name: &str) -> Option<String> {
    let id = egui::Id::new(("module's name", name));
    let typed = ui.data(|data| data.get_temp::<String>(id));
    let mut typed = typed.unwrap_or_else(|| name.to_string());
    let field = egui::TextEdit::singleline(&mut typed).desired_width(f32::INFINITY);
    let field = text_field(ui, id, field).response.response;
    let field =
        field.on_hover_text("The module's name. What imports it follows when you rename it");
    if field.has_focus() {
        ui.data_mut(|data| data.insert_temp(id, typed));
        return None;
    }
    // This also drops what is left from when the field went while the user was typing in it.
    ui.data_mut(|data| data.remove_temp::<String>(id));
    let is_given_up = ui.input(|input| input.key_pressed(egui::Key::Escape));
    (field.lost_focus() && !is_given_up && typed != name).then_some(typed)
}

/// Draws `parameters`, which are of the module `name`.
fn module_values(
    ui: &mut egui::Ui,
    name: &str,
    parameters: &[Parameter],
    model: &Model,
    actions: &mut Actions,
) {
    let owner = Owner::Module(name);
    let edited = values(
        ui,
        owner,
        name,
        parameters,
        model.longest(),
        model.model_unit(),
    );
    actions.edit(edited);
}

/// Shows the values that `script`, that of a step, uses of the object's modules. They are the
/// modules' own, so changing one here changes it for every step.
pub(super) fn values_used_by(
    ui: &mut egui::Ui,
    script: &Handle<ScriptSource>,
    model: &Model,
    actions: &mut Actions,
) {
    let compiled = model.scripts.get(script);
    let Some(script) = compiled.and_then(|compiled| compiled.script()) else {
        return;
    };
    for (name, text) in model.modules().into_iter().flatten() {
        let used: Vec<&str> = script.parameters_of(name).collect();
        if used.is_empty() {
            continue;
        }
        let mut parameters = model.module_parameters(name, text);
        parameters.retain(|parameter| used.contains(&parameter.name.as_str()));
        if parameters.is_empty() {
            continue;
        }
        ui.add_space(theme::space::SMALL);
        let from = ui
            .add(Divider::new(&label(name)).link())
            .on_hover_text("Show this module. Its values are the same for every step");
        if from.clicked() {
            actions.select = Some(Selection::Module(name.clone()));
        }
        module_values(ui, name, &parameters, model, actions);
    }
}

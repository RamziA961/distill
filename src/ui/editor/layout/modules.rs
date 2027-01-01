//! The object's modules in the pipeline panel: the list of them, the one that is selected, and the
//! values that the selected step uses of them.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_bevy::ScriptSource;
use distill_gpu::Parameter;
use distill_protocol::Command;

use super::{
    Actions, Model, Selection,
    row::Row,
    values::{Owner, values},
};
use crate::{
    object::Editing,
    ui::theme::{self, Divider, Icon},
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

/// Shows the module `name`, whose text is `text`: its name, a button to remove it, what is wrong with
/// it, and its values. What uses it is highlighted in the lists.
pub(super) fn module(
    ui: &mut egui::Ui,
    name: &str,
    text: &str,
    model: &Model,
    actions: &mut Actions,
) {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let remove = ui.add(egui::Button::new(Icon::Remove.glyph()).small());
            if remove.on_hover_text("Remove this module").clicked() {
                let name = name.to_string();
                actions.commands.push(Command::RemoveModule { name });
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(name).strong()).truncate());
            });
        });
    });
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

//! The pipeline panel, with the pipeline's steps and the one that is selected.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_bevy::{PipelineStatus, PipelineStep, StepKind};
use distill_protocol::Command;

use super::{
    Actions, Model, Selection, modules,
    row::Row,
    values::{Owner, values},
};
use crate::{
    action::Action,
    object::{Editing, operation},
    ui::{
        editor::{step_name, step_title, text_field::text_field},
        theme::{self, Button, Icon},
    },
};

/// Shows a button that opens the window for adding a step or a module, once there is a pipeline to
/// add it to.
pub(super) fn add_button(ui: &mut egui::Ui, model: &Model, requests: &mut MessageWriter<Action>) {
    if model.pipeline().is_none() {
        return;
    }
    let add = ui.add(Button::primary("+ Add").full_width());
    if add.on_hover_text(Action::Add.hint()).clicked() {
        requests.write(Action::Add);
    }
}

/// Shows the pipeline's steps in order, and what is wrong with the pipeline as a whole.
pub(super) fn steps(ui: &mut egui::Ui, editing: &Editing, model: &Model, actions: &mut Actions) {
    let Some((target, status, ..)) = model.targets.iter().next() else {
        ui.weak("Nothing is open. A model's steps are listed here.");
        return;
    };
    let Some(pipeline) = model.pipeline() else {
        ui.weak("Loading the pipeline…");
        pipeline_error(ui, status);
        return;
    };
    if pipeline.steps.is_empty() {
        ui.weak(match model.box_size() {
            Some(_) => "No steps: there is nothing here yet.",
            None => "No steps: the model is shown as voxelized.",
        });
    }
    let module = model.selected_module(editing);
    for (index, step) in pipeline.steps.iter().enumerate() {
        ui.horizontal(|ui| {
            let mut enabled = step.enabled;
            let switch = ui
                .checkbox(&mut enabled, "")
                .on_hover_text("Run this step; when off, it passes its input through");
            if switch.changed() {
                actions.commands.push(Command::SetEnabled {
                    step: index,
                    enabled,
                });
            }
            let previewed = target.preview == Some(index);
            // Start from the right. The name then gets the space that is left, and is cut off if
            // it is too long.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                actions
                    .commands
                    .extend(preview_button(ui, index, previewed));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let selected = module.is_none() && index == editing.selected;
                    let used = module.filter(|module| model.step_uses(step, module));
                    let row = Row::new(label(index, step, &model.asset_server))
                        .off(!step.enabled)
                        .failed(model.step_error(index).is_some())
                        .selected(selected)
                        .using(used);
                    let row = ui
                        .add(row)
                        .on_hover_text("Show this step below, and its script");
                    if row.clicked() {
                        actions.select = Some(Selection::Step(index));
                    }
                });
            });
        });
    }
    pipeline_error(ui, status);
}

/// Shows `step`, which is number `index`: its name, buttons to move and remove it, what is wrong
/// with it, its values, and those that it uses of the object's modules. For a built-in step, also
/// shows what it does.
pub(super) fn step(
    ui: &mut egui::Ui,
    index: usize,
    step: &PipelineStep,
    model: &Model,
    actions: &mut Actions,
) {
    let count = model.pipeline().map_or(0, |pipeline| pipeline.steps.len());
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            actions.commands.extend(step_buttons(ui, index, count));
            let mut name = step.name.clone().unwrap_or_default();
            let field = egui::TextEdit::singleline(&mut name)
                .hint_text(step_name(step, &model.asset_server))
                .desired_width(f32::INFINITY);
            let id = egui::Id::new(("step's name", index));
            let field = text_field(ui, id, field).response.response;
            if field.on_hover_text("The step's name").changed() {
                let rename = Command::RenameStep { step: index, name };
                actions.commands.push(rename);
            }
        });
    });
    if let Some(error) = model.step_error(index) {
        ui.colored_label(theme::ERROR.color, error.to_string());
    }
    let parameters = match &step.kind {
        StepKind::Script(script) => model.parameters(script),
        StepKind::BuiltIn(built_in) => operation::parameters(built_in),
    };
    // The fields for a script stay with it when steps move. Built-in steps can only be
    // identified by their position.
    let id = step.script().map(|script| script.id()).ok_or(index);
    let edited = values(
        ui,
        Owner::Step(index),
        id,
        &parameters,
        model.longest(),
        model.model_unit(),
    );
    actions.edit(edited);
    if let Some(script) = step.script() {
        modules::values_used_by(ui, script, model, actions);
    }
    if let Some(operation) = step.operation() {
        built_in(ui, operation);
    }
}

/// Shows what a step with `operation` does and when to use it.
fn built_in(ui: &mut egui::Ui, operation: distill_core::object::Operation) {
    let about = operation::about(operation);
    for text in [about.does, about.when] {
        ui.add_space(ui.spacing().item_spacing.y);
        ui.label(text);
    }
}

/// A button that shows the model as the step number `step` leaves it, or the result again if
/// that is already `previewed`.
fn preview_button(ui: &mut egui::Ui, step: usize, previewed: bool) -> Option<Command> {
    let hint = match previewed {
        true => "Show the result again",
        false => "Show the model as this step leaves it",
    };
    ui.selectable_label(previewed, Icon::Preview.glyph())
        .on_hover_text(hint)
        .clicked()
        .then_some(Command::Preview {
            step: (!previewed).then_some(step),
        })
}

/// Buttons to remove and move the step number `step` of `count`, placed from the right. Returns
/// the command of the one that was clicked.
fn step_buttons(ui: &mut egui::Ui, step: usize, count: usize) -> Option<Command> {
    let up = Command::MoveStep {
        step,
        to: step.saturating_sub(1),
    };
    let down = Command::MoveStep { step, to: step + 1 };
    let mut command = None;
    for (enabled, icon, hint, does) in [
        (
            true,
            Icon::Remove,
            "Remove this step",
            Command::RemoveStep { step },
        ),
        (step + 1 < count, Icon::MoveDown, "Move down", down),
        (step > 0, Icon::MoveUp, "Move up", up),
    ] {
        let button = ui
            .add_enabled(enabled, egui::Button::new(icon.glyph()).small())
            .on_hover_text(hint);
        if button.clicked() {
            command = Some(does);
        }
    }
    command
}

/// The text for a step, such as "2. ripple", after an icon for its kind.
fn label(index: usize, step: &PipelineStep, asset_server: &AssetServer) -> String {
    let kind = match step.kind {
        StepKind::Script(_) => Icon::Script,
        StepKind::BuiltIn(_) => Icon::BuiltIn,
    };
    format!("{} {}", kind.glyph(), step_title(index, step, asset_server))
}

fn pipeline_error(ui: &mut egui::Ui, status: Option<&PipelineStatus>) {
    if let Some(error) = status.and_then(PipelineStatus::error) {
        ui.colored_label(theme::ERROR.color, error.to_string());
    }
}

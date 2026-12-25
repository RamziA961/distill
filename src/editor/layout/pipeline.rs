//! The pipeline panel: the pipeline's steps, and the one selected.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_bevy::{PipelineStatus, PipelineStep, StepKind};
use distill_protocol::Operation;
use strum::IntoEnumIterator;

use super::{Actions, Model, values::values};
use crate::{
    command::Command,
    editor::{Editor, icon::Icon, step_name, step_title},
    operation,
};

/// The pipeline's steps, in order, what is wrong with the pipeline as a whole, and buttons
/// to add a step.
pub(super) fn steps(ui: &mut egui::Ui, editor: &Editor, model: &Model, actions: &mut Actions) {
    let Some((target, status, ..)) = model.targets.iter().next() else {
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
            // From the right, so the name has what is left, cut short if it is long.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                actions
                    .commands
                    .extend(preview_button(ui, index, previewed));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let selected = index == editor.selected;
                    let text = step_text(ui, index, step, status, &model.asset_server);
                    let row = ui
                        .add(egui::Button::selectable(selected, text).truncate())
                        .on_hover_text("Show this step below, and its script");
                    if row.clicked() && !selected {
                        actions.select = Some(index);
                    }
                });
            });
        });
    }
    actions.commands.extend(add_step(ui, model.is_empty()));
    pipeline_error(ui, status);
}

/// The selected step: its name, buttons to move and remove it, what is wrong with it, and
/// its values, or what it does if it is built in.
pub(super) fn selected_step(
    ui: &mut egui::Ui,
    editor: &Editor,
    model: &Model,
    actions: &mut Actions,
) {
    let Some((index, step)) = model.selected(editor) else {
        return;
    };
    ui.separator();
    let count = model.pipeline().map_or(0, |pipeline| pipeline.steps.len());
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            actions.commands.extend(step_buttons(ui, index, count));
            let mut name = step.name.clone().unwrap_or_default();
            let field = egui::TextEdit::singleline(&mut name)
                .hint_text(step_name(step, &model.asset_server))
                .desired_width(f32::INFINITY);
            if ui.add(field).on_hover_text("The step's name").changed() {
                let rename = Command::RenameStep { step: index, name };
                actions.commands.push(rename);
            }
        });
    });
    if let Some(error) = model.step_error(index) {
        ui.colored_label(ui.visuals().error_fg_color, error.to_string());
    }
    match &step.kind {
        StepKind::Script(script) => {
            let edited = values(ui, index, script, model.parameters(script));
            actions.commands.extend(edited.command);
            actions.dragging |= edited.dragging;
        }
        StepKind::BuiltIn(operation) => built_in(ui, *operation),
    }
}

/// What a step doing `operation` does and when to use it.
fn built_in(ui: &mut egui::Ui, operation: distill_core::object::Operation) {
    let about = operation::about(operation);
    for text in [about.does, about.when] {
        ui.add_space(ui.spacing().item_spacing.y);
        ui.label(text);
    }
}

/// Buttons to add a step: one with a script of its own, and one of those built in. Gives the
/// command adding the one clicked. `empty` is whether the model has nothing in it yet.
fn add_step(ui: &mut egui::Ui, empty: bool) -> Option<Command> {
    let hint = match empty {
        true => "Add a step with a script of its own, starting with a shape",
        false => "Add a step with a script of its own, starting blank",
    };
    ui.horizontal(|ui| {
        let script = ui.button(format!("{} + Script", Icon::Script.glyph()));
        let built_in = format!("{} + Built in", Icon::BuiltIn.glyph());
        let chosen = ui.menu_button(built_in, built_in_steps).inner.flatten();
        (script.on_hover_text(hint).clicked())
            .then_some(None)
            .or(chosen.map(Some))
    })
    .inner
    .map(|built_in| Command::AddStep {
        name: None,
        script: None,
        built_in,
    })
}

/// How wide the list of built-in steps is, in logical pixels.
const BUILT_IN_WIDTH: f32 = 280.0;

/// The steps built in, each with what it does, and the one clicked.
fn built_in_steps(ui: &mut egui::Ui) -> Option<Operation> {
    ui.set_width(BUILT_IN_WIDTH);
    let mut chosen = None;
    for operation in Operation::iter() {
        let about = operation::about(operation::from_client(operation));
        let mut text = egui::text::LayoutJob::default();
        let title = egui::TextStyle::Button.resolve(ui.style());
        let does = egui::TextStyle::Small.resolve(ui.style());
        let visuals = ui.visuals();
        for (line, font, color) in [
            (
                format!("{}\n", about.title),
                title,
                visuals.strong_text_color(),
            ),
            (about.does.to_string(), does, visuals.text_color()),
        ] {
            text.append(&line, 0.0, egui::TextFormat::simple(font, color));
        }
        let row = egui::Button::new(text).wrap();
        let row = ui.add_sized([ui.available_width(), 0.0], row);
        if row.on_hover_text(about.when).clicked() {
            chosen = Some(operation);
        }
    }
    chosen
}

/// Shows the model as step `step` leaves it, or the result again if it is `previewed`.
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

/// Buttons to remove and move step `step` of `count`, from the right, and the command of the
/// one clicked.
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

/// "2. ripple", after an icon of its kind, marked when the step is off or failing.
fn step_text(
    ui: &egui::Ui,
    index: usize,
    step: &PipelineStep,
    status: Option<&PipelineStatus>,
    asset_server: &AssetServer,
) -> egui::RichText {
    let kind = match step.kind {
        StepKind::Script(_) => Icon::Script,
        StepKind::BuiltIn(_) => Icon::BuiltIn,
    };
    let label = format!("{} {}", kind.glyph(), step_title(index, step, asset_server));
    let failed = status.is_some_and(|status| status.step_error(index).is_some());
    match (step.enabled, failed) {
        (false, _) => egui::RichText::new(label).weak(),
        (true, true) => egui::RichText::new(format!("{label} {}", Icon::Failed.glyph()))
            .color(ui.visuals().error_fg_color),
        (true, false) => egui::RichText::new(label),
    }
}

fn pipeline_error(ui: &mut egui::Ui, status: Option<&PipelineStatus>) {
    if let Some(error) = status.and_then(PipelineStatus::error) {
        ui.colored_label(ui.visuals().error_fg_color, error.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What clicking at `pos` in the list of built-in steps gives.
    fn click(ctx: &egui::Context, pos: egui::Pos2) -> Option<Operation> {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: default(),
        };
        let frames = [
            vec![egui::Event::PointerMoved(pos)],
            vec![button(true)],
            vec![button(false)],
        ];
        let mut chosen = None;
        for events in frames {
            let input = egui::RawInput {
                events,
                ..default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                chosen = chosen.or(built_in_steps(ui));
            });
            // Nothing draws the frame, so its font textures are never uploaded.
            output.textures_delta.clear();
        }
        chosen
    }

    #[test]
    fn every_built_in_step_can_be_added() {
        let ctx = egui::Context::default();
        let mut added: Vec<_> = (0..40)
            .filter_map(|row| click(&ctx, egui::pos2(20.0, 4.0 * row as f32)))
            .collect();
        added.dedup();
        assert_eq!(added, Operation::iter().collect::<Vec<_>>());
    }
}

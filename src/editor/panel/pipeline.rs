//! The pipeline window: the object's file and export buttons, and the pipeline's steps.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_bevy::{PipelineStatus, PipelineStep, WorkBox};
use distill_protocol::{Operation, SliceKind};
use strum::IntoEnumIterator;

use super::{Actions, Model};
use crate::{
    command::Command,
    editor::{Editor, icon::Icon, step_name},
    keymap::Action,
    operation,
    output::PickedSliceKind,
};

/// Buttons to start, open, import and save the object, their keys shown on hover. Saving waits
/// for an object to be open.
pub(super) fn file_buttons(ui: &mut egui::Ui, open: bool, requests: &mut MessageWriter<Action>) {
    ui.horizontal_wrapped(|ui| {
        for action in [
            Action::New,
            Action::Open,
            Action::ImportMesh,
            Action::Save,
            Action::SaveAs,
        ] {
            let saves = matches!(action, Action::Save | Action::SaveAs);
            action_button(ui, action, open || !saves, requests);
        }
    });
    ui.separator();
}

/// Buttons to export the object as a mesh or as PNG slices, with what the slices show.
/// Both wait for an object to be open.
pub(super) fn export_buttons(
    ui: &mut egui::Ui,
    open: bool,
    slice_kind: &mut ResMut<PickedSliceKind>,
    requests: &mut MessageWriter<Action>,
) {
    ui.horizontal_wrapped(|ui| {
        action_button(ui, Action::ExportMesh, open, requests);
        action_button(ui, Action::ExportSlices, open, requests);
        let mut picked = slice_kind.0;
        egui::ComboBox::from_id_salt("slice type")
            .selected_text(picked.name())
            .show_ui(ui, |ui| {
                for kind in SliceKind::iter() {
                    ui.selectable_value(&mut picked, kind, kind.name());
                }
            })
            .response
            .on_hover_text("What the slices show");
        if picked != slice_kind.0 {
            slice_kind.0 = picked;
        }
    });
    ui.separator();
}

/// A small button that sends `action`, named by it and with its keys on hover.
fn action_button(
    ui: &mut egui::Ui,
    action: Action,
    enabled: bool,
    requests: &mut MessageWriter<Action>,
) {
    let button = ui
        .add_enabled(enabled, egui::Button::new(action.name()).small())
        .on_hover_text(action.hint());
    if button.clicked() {
        requests.write(action);
    }
}

/// The size of the box `model`, with no mesh, is worked on in. Changing it voxelizes the
/// object again, so it is set once a drag or an edit ends, and the editor holds it until
/// then.
pub(super) fn work_box(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    model: Entity,
    size: f32,
    actions: &mut Actions,
) {
    ui.horizontal(|ui| {
        ui.label("Work box");
        let mut edited = editor.take_box_size(model).unwrap_or(size);
        // A field of its own for each model, so text typed for one is not left for the next.
        let field = ui
            .push_id(model, |ui| {
                ui.add(
                    egui::DragValue::new(&mut edited)
                        .speed(f64::from(size) * 0.01)
                        .range(WorkBox::SIDES),
                )
            })
            .inner
            .on_hover_text(
                "The side of the box to work in, in model units. It sets how fine the detail \
                 is: about the model's size is best. Shapes can reach past it.",
            );
        if edited == size {
            return;
        }
        if field.dragged() || field.has_focus() {
            editor.hold_box_size(model, edited);
        } else {
            actions.commands.push(Command::SetBoxSize { size: edited });
        }
    });
    ui.separator();
}

/// The pipeline's steps, in order, what is wrong with the pipeline as a whole, and a button
/// to add a step.
pub(super) fn steps(ui: &mut egui::Ui, editor: &Editor, model: &Model, actions: &mut Actions) {
    let Some((target, status)) = model.targets.iter().next() else {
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
            let selected = index == editor.selected;
            let text = step_text(ui, index, step, status, &model.asset_server);
            let hint = match step.operation() {
                Some(_) => "Show what this step does",
                None => "Edit this step's script",
            };
            let row = ui.selectable_label(selected, text).on_hover_text(hint);
            if row.clicked() && !selected {
                actions.select = Some(index);
            }
            let previewed = target.preview == Some(index);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let command = step_buttons(ui, index, pipeline.steps.len(), previewed);
                actions.commands.extend(command);
            });
        });
    }
    let added = ui.menu_button("+ Add step", |ui| new_steps(ui, model.is_empty()));
    actions.commands.extend(added.inner.flatten());
    pipeline_error(ui, status);
}

/// The steps there are to add, a script and then each built in, and the command adding the
/// one clicked. `empty` is whether the model has nothing in it yet.
fn new_steps(ui: &mut egui::Ui, empty: bool) -> Option<Command> {
    let mut command = None;
    let mut choice = |ui: &mut egui::Ui, title, hint, built_in| {
        if ui.button(title).on_hover_text(hint).clicked() {
            command = Some(Command::AddStep {
                name: None,
                script: None,
                built_in,
            });
        }
    };
    let script = match empty {
        true => "A step with a new script, to start from",
        false => "A step with a new, blank script",
    };
    choice(ui, "Script", script, None);
    ui.separator();
    ui.weak("Built in");
    for built_in in Operation::iter() {
        let about = operation::about(operation::from_client(built_in));
        choice(ui, about.title, about.does, Some(built_in));
    }
    command
}

/// Buttons to remove, move and preview step `step` of `count`, from the right, and the
/// command of the one clicked.
fn step_buttons(ui: &mut egui::Ui, step: usize, count: usize, previewed: bool) -> Option<Command> {
    let mut command = None;
    let mut button = |ui: &mut egui::Ui, enabled, label, hint, does: Command| {
        let button = ui
            .add_enabled(enabled, egui::Button::new(label).small())
            .on_hover_text(hint);
        if button.clicked() {
            command = Some(does);
        }
    };
    let remove = Command::RemoveStep { step };
    button(ui, true, Icon::Remove.glyph(), "Remove this step", remove);
    let down = Command::MoveStep { step, to: step + 1 };
    button(
        ui,
        step + 1 < count,
        Icon::MoveDown.glyph(),
        "Move down",
        down,
    );
    let up = Command::MoveStep {
        step,
        to: step.saturating_sub(1),
    };
    button(ui, step > 0, Icon::MoveUp.glyph(), "Move up", up);
    let preview = ui
        .selectable_label(previewed, Icon::Preview.glyph())
        .on_hover_text(if previewed {
            "Show the result again"
        } else {
            "Show the model as this step leaves it"
        });
    if preview.clicked() {
        command = Some(Command::Preview {
            step: (!previewed).then_some(step),
        });
    }
    command
}

/// "2. ripple", marked when the step is off or failing.
fn step_text(
    ui: &egui::Ui,
    index: usize,
    step: &PipelineStep,
    status: Option<&PipelineStatus>,
    asset_server: &AssetServer,
) -> egui::RichText {
    let label = format!("{}. {}", index + 1, step_name(step, asset_server));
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

    /// What clicking at `pos` in the list of steps to add gives.
    fn click(ctx: &egui::Context, pos: egui::Pos2) -> Option<Command> {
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
        let mut command = None;
        for events in frames {
            let input = egui::RawInput {
                events,
                ..default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                command = command.take().or(new_steps(ui, false));
            });
            // Nothing draws the frame, so its font textures are never uploaded.
            output.textures_delta.clear();
        }
        command
    }

    #[test]
    fn a_script_and_every_built_in_step_can_be_added() {
        let ctx = egui::Context::default();
        let mut added: Vec<_> = (0..40)
            .filter_map(|row| click(&ctx, egui::pos2(20.0, 4.0 * row as f32)))
            .map(|command| match command {
                Command::AddStep { built_in, .. } => built_in,
                command => panic!("{command:?} adds no step"),
            })
            .collect();
        added.dedup();
        let built_in = Operation::iter().map(Some);
        assert_eq!(
            added,
            std::iter::once(None).chain(built_in).collect::<Vec<_>>()
        );
    }
}

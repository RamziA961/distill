//! The bar across the top of the window. It has what can be done with the whole object, buttons
//! for the panels, the settings and connecting an agent, and the rate at which the 3D view is drawn.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_core::WorkBox;
use distill_protocol::Command;

use super::{Actions, Model, history};
use crate::{
    action::Action,
    files,
    object::{Editing, History},
    ui::{
        editor::{Editor, ScriptPlace, frame_rate},
        export_panel,
        restore_menu::RestoreMenu,
        theme::Icon,
    },
};

/// Draws the content of the bar. The `size` of the model is shown if it has one.
#[allow(clippy::too_many_arguments)]
pub(super) fn contents(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    editing: &mut Editing,
    model: &Model,
    history: &History,
    restore_menu: &mut RestoreMenu,
    size: Option<&str>,
    requests: &mut MessageWriter<Action>,
    actions: &mut Actions,
) {
    let open = !model.targets.is_empty();
    egui::MenuBar::new().ui(ui, |ui| {
        ui.menu_button("File", |ui| file_menu(ui, open, requests));
        let export = ui.add_enabled(open, egui::Button::new(Action::Export.name()));
        export_panel::place_panel(ui.ctx(), export.rect);
        if export.on_hover_text(Action::Export.hint()).clicked() {
            requests.write(Action::Export);
        }
        restore_menu.draw(ui);
        ui.separator();
        history::undo_buttons(ui, history, requests);
        history::menu(ui, history, actions);
        if let (Some(size), Some(object)) = (model.box_size(), &model.object) {
            ui.separator();
            work_box(ui, editing, object.model(), size, actions);
        }
        if open {
            ui.separator();
            let button = ui.button(size.unwrap_or(Action::Size.name()));
            let hint = "The size of the model along X, Y and Z. Click to change it.";
            if button.on_hover_text(hint).clicked() {
                requests.write(Action::Size);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut show_script = editor.script != ScriptPlace::Hidden;
            let script = ui.toggle_value(&mut show_script, Icon::Script.glyph());
            if script.on_hover_text("Script editor").changed() {
                editor.script = match show_script {
                    true => ScriptPlace::Panel,
                    false => ScriptPlace::Hidden,
                };
            }
            ui.toggle_value(&mut editor.show_pipeline, Icon::Pipeline.glyph())
                .on_hover_text("Pipeline");
            ui.separator();
            action_button(ui, Icon::Settings, Action::Settings, requests);
            // Agents cannot reach the website.
            if !cfg!(target_family = "wasm") {
                action_button(ui, Icon::Agent, Action::ConnectAgent, requests);
            }
            ui.separator();
            frame_rate::label(ui, editor.frame_rate);
        });
    });
}

/// A button with an icon that asks for `action`.
fn action_button(
    ui: &mut egui::Ui,
    icon: Icon,
    action: Action,
    requests: &mut MessageWriter<Action>,
) {
    let button = ui.button(icon.glyph());
    if button.on_hover_text(action.hint()).clicked() {
        requests.write(action);
    }
}

/// The menu to start, open, import and save an object. Saving is only possible if one is open.
fn file_menu(ui: &mut egui::Ui, open: bool, requests: &mut MessageWriter<Action>) {
    for action in [Action::New, Action::Open, Action::ImportMesh] {
        menu_item(ui, action, true, requests);
    }
    ui.separator();
    menu_item(ui, Action::Save, open, requests);
    // In a browser, the object is downloaded in both cases.
    if files::ON_DISK {
        menu_item(ui, Action::SaveAs, open, requests);
    }
}

/// A menu item that sends `action`, with its keys shown next to it.
fn menu_item(
    ui: &mut egui::Ui,
    action: Action,
    enabled: bool,
    requests: &mut MessageWriter<Action>,
) {
    let item = egui::Button::new(action.name()).shortcut_text(action.keys().unwrap_or_default());
    if ui.add_enabled(enabled, item).clicked() {
        requests.write(action);
    }
}

/// The field for the size of the box in which `model`, which has no mesh, is worked on. A change
/// voxelizes the object again. The size is therefore only set when a drag or an edit ends, and
/// the editor keeps it until then.
pub(super) fn work_box(
    ui: &mut egui::Ui,
    editing: &mut Editing,
    model: Entity,
    size: f32,
    actions: &mut Actions,
) {
    ui.horizontal(|ui| {
        ui.label("Work box");
        let mut edited = editing.take_box_size(model).unwrap_or(size);
        // Each model has a field of its own, so that text typed for one is not still there for
        // the next.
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
            editing.hold_box_size(model, edited);
        } else {
            actions.commands.push(Command::SetBoxSize { size: edited });
        }
    });
}

//! The bar across the top of the window: what is done with the object as a whole, which
//! panels are shown, and how fast the 3D view is drawn.

use bevy::prelude::*;
use bevy_egui::egui;
use distill_bevy::WorkBox;
use distill_protocol::SliceKind;
use strum::IntoEnumIterator;

use super::{Actions, Model, history};
use crate::{
    command::Command,
    editor::{Editor, ScriptPlace, frame_rate, icon::Icon},
    keymap::Action,
    object::History,
    output::PickedSliceKind,
};

/// Draws the bar's contents.
pub(super) fn contents(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    model: &Model,
    history: &History,
    slice_kind: &mut ResMut<PickedSliceKind>,
    requests: &mut MessageWriter<Action>,
    actions: &mut Actions,
) {
    let open = !model.targets.is_empty();
    egui::MenuBar::new().ui(ui, |ui| {
        ui.menu_button("File", |ui| file_menu(ui, open, requests));
        ui.menu_button("Export", |ui| export_menu(ui, open, slice_kind, requests));
        ui.separator();
        history::undo_buttons(ui, history, requests);
        history::menu(ui, history, actions);
        if let (Some(size), Some(object)) = (model.box_size(), &model.object) {
            ui.separator();
            work_box(ui, editor, object.model(), size, actions);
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
            frame_rate::label(ui, editor.frame_rate);
        });
    });
}

/// Starts, opens, imports and saves the object. Saving waits for one to be open.
fn file_menu(ui: &mut egui::Ui, open: bool, requests: &mut MessageWriter<Action>) {
    for action in [Action::New, Action::Open, Action::ImportMesh] {
        menu_item(ui, action, true, requests);
    }
    ui.separator();
    for action in [Action::Save, Action::SaveAs] {
        menu_item(ui, action, open, requests);
    }
}

/// Exports the object, once one is open, as a mesh or as PNG slices of a kind picked, which
/// the slices' keys then export again.
fn export_menu(
    ui: &mut egui::Ui,
    open: bool,
    slice_kind: &mut ResMut<PickedSliceKind>,
    requests: &mut MessageWriter<Action>,
) {
    menu_item(ui, Action::ExportMesh, open, requests);
    ui.separator();
    ui.weak(Action::ExportSlices.hint());
    for kind in SliceKind::iter() {
        let picked = slice_kind.0 == kind;
        let item = egui::Button::selectable(picked, kind.name());
        if ui.add_enabled(open, item).clicked() {
            slice_kind.0 = kind;
            requests.write(Action::ExportSlices);
        }
    }
}

/// An item of a menu that sends `action`, with its keys beside it.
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
}

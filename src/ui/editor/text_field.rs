//! Text fields that can also cut, copy and paste from a menu.

use bevy_egui::egui::{self, Event, PointerButton, text_edit::TextEditState};

use crate::ui::clipboard::{paste_in, send_to, take_sent};

pub const CUT: &str = "Cut";
pub const COPY: &str = "Copy";
pub const PASTE: &str = "Paste";

/// Draws `field` with the ID `id`, and with a menu when it is right-clicked.
pub fn text_field(
    ui: &mut egui::Ui,
    id: egui::Id,
    field: egui::TextEdit<'_>,
) -> egui::text_edit::TextEditOutput {
    let ctx = ui.ctx().clone();
    let selected = |state: &TextEditState| state.cursor.char_range();
    let before = TextEditState::load(&ctx, id).as_ref().and_then(selected);
    // Do not do this if the user is now typing in another field, as reading the clipboard can
    // take a while.
    let sent = take_sent(&ctx, id).filter(|_| ctx.memory(|memory| memory.has_focus(id)));
    let is_sent = sent.is_some();
    if let Some(event) = sent {
        ctx.input_mut(|input| input.events.push(event));
    }

    let mut output = field.id(id).show(ui);

    if is_sent {
        // The event is only for this field.
        ctx.input_mut(|input| input.events.pop());
    }

    // Every button moves the cursor, but the menu is for the selected text, so keep the
    // selection.
    let (pressed, down) = ctx.input(|input| {
        let pointer = &input.pointer;
        let right = PointerButton::Secondary;
        (pointer.button_pressed(right), pointer.button_down(right))
    });
    let keep = before.filter(|range| down && (!pressed || !range.is_empty()));
    if keep.is_some() && output.response.contains_pointer() {
        output.state.cursor.set_char_range(keep);
        output.state.clone().store(&ctx, id);
    }

    let any_selected = selected(&output.state).is_some_and(|range| !range.is_empty());
    let menu = output.response.context_menu(|ui| {
        for (name, event) in [(CUT, Event::Cut), (COPY, Event::Copy)] {
            if ui
                .add_enabled(any_selected, egui::Button::new(name))
                .clicked()
            {
                send_to(&ctx, id, event);
                ui.close();
            }
        }
        if ui.button(PASTE).clicked() {
            paste_in(&ctx, id);
            ui.close();
        }
    });
    if menu.is_some() {
        // Clicks in the menu take the focus away, and with it the selection.
        ctx.memory_mut(|memory| memory.request_focus(id));
    }
    output
}

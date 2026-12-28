//! What opens in the middle of the window and has to be closed first, such as questions and
//! errors.

use bevy_egui::egui;

use crate::ui::{
    editor::Icon,
    theme::{self, padding, space},
};

/// The width of a dialog without its margins, in logical pixels.
pub const WIDTH: f32 = 340.0;

/// Shows `contents` in the middle of the window, above everything else, which gets no clicks or
/// keys until it is closed. Everything that asks the user something in this way uses this
/// function.
///
/// `contents` is told whether nothing else is above it, as it may only use the keys in that
/// case. Returns what `contents` returns, and whether the user left with Escape or a click
/// outside.
pub fn modal<T>(
    ctx: &egui::Context,
    id: &str,
    contents: impl FnOnce(&mut egui::Ui, bool) -> T,
) -> (T, bool) {
    let frame = egui::Frame::window(&ctx.global_style()).inner_margin(padding::DIALOG);
    let modal = egui::Modal::new(egui::Id::new(id)).frame(frame);
    let layer = modal.area.layer();
    let on_top = ctx.memory(|memory| memory.top_modal_layer().is_none_or(|top| top == layer));
    let shown = modal.show(ctx, |ui| contents(ui, on_top));
    let left = shown.should_close();
    (shown.inner, left)
}

/// Whether anything shown with [`modal`] is open in the window that `ctx` draws. The keys are
/// then not meant for what is under it.
pub fn is_open(ctx: &egui::Context) -> bool {
    ctx.memory(|memory| memory.top_modal_layer().is_some())
}

/// Shows a dialog in the middle of the window until it is answered. It has a `title`, a `body`
/// below it if there is more to say, and `buttons`, placed from the right. `buttons` is told
/// whether the keys are meant for the dialog. Returns what `buttons` returns, and whether the
/// user left with Escape or a click outside.
pub fn show<T>(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    body: &str,
    buttons: impl FnOnce(&mut egui::Ui, bool) -> T,
) -> (T, bool) {
    modal(ctx, id, |ui, on_top| {
        ui.set_width(WIDTH);
        theme::spaced(ui);
        ui.horizontal_top(|ui| {
            ui.label(
                egui::RichText::new(Icon::Failed.glyph())
                    .size(theme::ICON_SIZE)
                    .color(theme::ERROR.color),
            );
            ui.vertical(|ui| {
                theme::title(ui, title);
                if !body.is_empty() {
                    theme::quiet(ui, body);
                }
            });
        });
        ui.add_space(space::MEDIUM);
        button_row(ui, |ui| buttons(ui, on_top))
    })
}

/// Places the `buttons` at the bottom of a dialog in a row, from the right.
pub fn button_row<T>(ui: &mut egui::Ui, buttons: impl FnOnce(&mut egui::Ui) -> T) -> T {
    let row = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(egui::vec2(WIDTH, theme::BUTTON_HEIGHT), row, buttons)
        .inner
}

/// Shows `error`, whose text says what failed and then why. Returns whether it was closed.
pub fn show_error(ctx: &egui::Context, error: &str) -> bool {
    let (title, body) = what_and_why(error);
    let (closed, left) = show(ctx, "error", title, &body, |ui, on_top| {
        let enter = on_top && ui.input(|input| input.key_pressed(egui::Key::Enter));
        theme::main_button(ui, "OK") || enter
    });
    closed || left
}

/// Splits an error into what failed, and why, as a separate sentence.
fn what_and_why(error: &str) -> (&str, String) {
    let Some((what, why)) = error.split_once(": ") else {
        return (error, String::new());
    };
    let mut letters = why.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    let mut why: String = first.chain(letters).collect();
    if !why.ends_with(['.', '!', '?']) {
        why.push('.');
    }
    (what, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_is_split_into_what_failed_and_why() {
        assert_eq!(
            what_and_why("Could not open cow.obj: the mesh cannot be read: it is empty"),
            (
                "Could not open cow.obj",
                "The mesh cannot be read: it is empty.".to_string()
            )
        );
        let whole = "No object is open.";
        assert_eq!(what_and_why(whole), (whole, String::new()));
    }
}

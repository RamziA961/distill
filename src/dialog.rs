//! The look that is shared by everything that opens over the window: questions and errors in the
//! middle, and the Export panel.

use bevy_egui::egui;

use crate::editor::Icon;

/// The space around the content of a dialog.
pub const MARGIN: i8 = 14;
pub const ROUNDING: u8 = 6;
/// The colour of explanations. It is quieter than other text, but still easy to read.
pub const QUIET: egui::Color32 = egui::Color32::from_gray(150);
pub const FAILED: egui::Color32 = egui::Color32::from_rgb(240, 120, 105);

/// The width of a dialog without its margins, in logical pixels.
const WIDTH: f32 = 340.0;
const BUTTON: egui::Vec2 = egui::vec2(84.0, 30.0);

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
    margin: i8,
    contents: impl FnOnce(&mut egui::Ui, bool) -> T,
) -> (T, bool) {
    let frame = egui::Frame::window(&ctx.global_style()).inner_margin(margin);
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
    modal(ctx, id, MARGIN + 4, |ui, on_top| {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        ui.horizontal_top(|ui| {
            ui.label(
                egui::RichText::new(Icon::Failed.glyph())
                    .size(20.0)
                    .color(FAILED),
            );
            ui.vertical(|ui| {
                ui.add_space(1.0);
                ui.add(egui::Label::new(egui::RichText::new(title).size(15.0).strong()).wrap());
                if !body.is_empty() {
                    quiet(ui, body);
                }
            });
        });
        ui.add_space(6.0);
        let row = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(egui::vec2(WIDTH, BUTTON.y), row, |ui| buttons(ui, on_top))
            .inner
    })
}

/// Shows `error`, whose text says what failed and then why. Returns whether it was closed.
pub fn show_error(ctx: &egui::Context, error: &str) -> bool {
    let (title, body) = what_and_why(error);
    let (closed, left) = show(ctx, "error", title, &body, |ui, on_top| {
        let enter = on_top && ui.input(|input| input.key_pressed(egui::Key::Enter));
        main_button(ui, "OK") || enter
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

/// Draws `text` as an explanation.
pub fn quiet(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(QUIET)).wrap());
}

/// The button that the user most likely wants, with a filled background. Returns whether it was
/// clicked.
pub fn main_button(ui: &mut egui::Ui, text: &str) -> bool {
    let look = ui.visuals().selection;
    let text = egui::RichText::new(text).color(look.stroke.color);
    add_button(ui, egui::Button::new(text).fill(look.bg_fill))
}

/// A button for another choice. Returns whether it was clicked.
pub fn button(ui: &mut egui::Ui, text: &str) -> bool {
    add_button(ui, egui::Button::new(text))
}

/// A button for a choice that loses something. Returns whether it was clicked.
pub fn losing_button(ui: &mut egui::Ui, text: &str) -> bool {
    add_button(
        ui,
        egui::Button::new(egui::RichText::new(text).color(FAILED)),
    )
}

fn add_button(ui: &mut egui::Ui, button: egui::Button) -> bool {
    ui.add(button.corner_radius(ROUNDING).min_size(BUTTON))
        .clicked()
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

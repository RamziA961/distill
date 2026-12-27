//! The pieces that panels and dialogs are built from.

use bevy_egui::egui;

use super::{
    BUTTON_HEIGHT, DONE, ERROR, QUIET, ROUNDING, ROW_HEIGHT, TINT, TITLE_SIZE, WARNING, space,
};
use crate::editor::Icon;

/// The least width of a button that ends a dialog, in logical pixels.
const BUTTON_WIDTH: f32 = 84.0;

/// What a message is about, which gives it its colour and icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Something failed.
    Error,
    /// Something may be wrong.
    Warning,
    /// Something has been done.
    Done,
}

impl Tone {
    pub fn color(self) -> egui::Color32 {
        match self {
            Self::Error => ERROR,
            Self::Warning => WARNING,
            Self::Done => DONE,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Error | Self::Warning => Icon::Failed,
            Self::Done => Icon::Done,
        }
    }
}

/// Puts the usual space between the things in `ui`. Dialogs and cards start with this.
pub fn spaced(ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing = egui::Vec2::splat(space::MEDIUM);
}

/// The title of a dialog.
pub fn title(ui: &mut egui::Ui, text: &str) {
    let text = egui::RichText::new(text).size(TITLE_SIZE).strong();
    ui.add(egui::Label::new(text).wrap());
}

/// An explanation.
pub fn quiet(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(QUIET)).wrap());
}

/// Says `text` in a box, which is as wide as `ui`.
pub fn message(ui: &mut egui::Ui, tone: Tone, text: &str) {
    messages(ui, tone, [(text, "")]);
}

/// Says several things in one box. Each is a text, and an explanation that is shown when the
/// pointer is over it, unless it is empty. Only the icons have the colour of the `tone`, so that
/// the text stays easy to read.
pub fn messages<'a>(
    ui: &mut egui::Ui,
    tone: Tone,
    messages: impl IntoIterator<Item = (&'a str, &'a str)>,
) {
    boxed(ui, tone.color().gamma_multiply(TINT), space::MEDIUM, |ui| {
        for (text, more) in messages {
            let row = ui.horizontal_top(|ui| {
                let icon = egui::RichText::new(tone.icon().glyph()).color(tone.color());
                ui.add(egui::Label::new(icon).selectable(false));
                ui.add(egui::Label::new(text).selectable(false).wrap());
            });
            if !more.is_empty() {
                row.response.on_hover_text(more);
            }
        }
    });
}

/// Shows `contents` on a background of its own, which is tinted with `color`.
pub fn card(ui: &mut egui::Ui, color: egui::Color32, contents: impl FnOnce(&mut egui::Ui)) {
    boxed(ui, color.gamma_multiply(TINT), space::LARGE, contents);
}

/// Shows `contents`, which is code to read or to copy, on a dark background.
pub fn code_box(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    let fill = ui.visuals().extreme_bg_color;
    boxed(ui, fill, space::MEDIUM, contents);
}

fn boxed(
    ui: &mut egui::Ui,
    fill: egui::Color32,
    margin: f32,
    contents: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(fill)
        .corner_radius(ROUNDING)
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            spaced(ui);
            contents(ui);
        });
}

/// A row that shows the page called `name`, and is marked if it is the one shown. It is as wide
/// as `ui`. Returns whether it was clicked.
pub fn tab(ui: &mut egui::Ui, shown: bool, name: &str) -> bool {
    // The empty space after the name keeps it on the left of the wide button.
    let row = egui::Button::selectable(shown, name)
        .right_text("")
        .min_size(egui::vec2(ui.available_width(), ROW_HEIGHT));
    let row = ui.add(row);
    // Without this, the empty text is part of the name that screen readers say.
    row.widget_info(|| {
        let kind = egui::WidgetType::SelectableLabel;
        egui::WidgetInfo::selected(kind, true, shown, name)
    });
    row.clicked()
}

/// The button that the user most likely wants, with a filled background. Returns whether it was
/// clicked.
pub fn main_button(ui: &mut egui::Ui, text: &str) -> bool {
    let button = filled(ui, text);
    add_button(ui, button)
}

/// The main button of a panel, which is as wide as the panel. Returns whether it was clicked.
pub fn wide_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    let size = egui::vec2(ui.available_width(), BUTTON_HEIGHT);
    let button = filled(ui, text).corner_radius(ROUNDING).min_size(size);
    // This keeps the text in the middle.
    ui.vertical_centered_justified(|ui| ui.add_enabled(enabled, button).clicked())
        .inner
}

/// A button for another choice. Returns whether it was clicked.
pub fn button(ui: &mut egui::Ui, text: &str) -> bool {
    add_button(ui, egui::Button::new(text))
}

/// A button for a choice that loses something. Returns whether it was clicked.
pub fn losing_button(ui: &mut egui::Ui, text: &str) -> bool {
    let text = egui::RichText::new(text).color(ERROR);
    add_button(ui, egui::Button::new(text))
}

fn filled(ui: &egui::Ui, text: &str) -> egui::Button<'static> {
    let look = ui.visuals().selection;
    egui::Button::new(egui::RichText::new(text).color(look.stroke.color)).fill(look.bg_fill)
}

fn add_button(ui: &mut egui::Ui, button: egui::Button) -> bool {
    let size = egui::vec2(BUTTON_WIDTH, BUTTON_HEIGHT);
    ui.add(button.corner_radius(ROUNDING).min_size(size))
        .clicked()
}

//! The buttons that end a dialog or a panel.

use bevy_egui::egui::{self, RichText};

use super::{BUTTON_HEIGHT, ERROR, PRIMARY, ROUNDING};

/// The least width of a button, in logical pixels.
const LEAST_WIDTH: f32 = 84.0;

/// A button that stands for a choice, such as "Save" or "Cancel". First say what kind of choice it
/// is, and then how it looks: `ui.add(Button::primary("Export").full_width())`.
#[must_use = "it is only drawn once it is added to a `Ui`"]
pub struct Button {
    look: egui::Button<'static>,
    is_full_width: bool,
}

impl Button {
    /// The choice that the user most likely wants. There is at most one in a dialog or a panel.
    pub fn primary(text: &str) -> Self {
        let text = RichText::new(text).color(PRIMARY.on_fill);
        Self::new(egui::Button::new(text).fill(PRIMARY.fill))
    }

    /// Any other choice.
    pub fn secondary(text: &str) -> Self {
        // The theme gives every ordinary control the secondary colours.
        Self::new(egui::Button::new(text.to_string()))
    }

    /// A choice that loses something.
    pub fn danger(text: &str) -> Self {
        Self::new(egui::Button::new(RichText::new(text).color(ERROR.color)))
    }

    fn new(look: egui::Button<'static>) -> Self {
        Self {
            look: look.corner_radius(ROUNDING),
            is_full_width: false,
        }
    }

    /// Makes the button as wide as the space that it is in.
    pub fn full_width(mut self) -> Self {
        self.is_full_width = true;
        self
    }
}

impl egui::Widget for Button {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        if self.is_full_width {
            let size = egui::vec2(ui.available_width(), BUTTON_HEIGHT);
            // This keeps the text in the middle.
            ui.vertical_centered_justified(|ui| ui.add(self.look.min_size(size)))
                .inner
        } else {
            ui.add(self.look.min_size(egui::vec2(LEAST_WIDTH, BUTTON_HEIGHT)))
        }
    }
}

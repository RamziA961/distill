//! A line between the parts of a panel, with a name.

use bevy_egui::egui;

use super::{HOVERED, space, surface, text};

/// A line across a panel that starts with the name of what comes below it. It can also lead
/// somewhere: `if ui.add(Divider::new("wheel").link()).clicked()`.
#[must_use = "it is only drawn once it is added to a `Ui`"]
pub struct Divider<'a> {
    name: &'a str,
    is_link: bool,
}

impl<'a> Divider<'a> {
    pub fn new(name: &'a str) -> Self {
        Self {
            name,
            is_link: false,
        }
    }

    /// Lets the user click it, to go to what it names.
    pub fn link(mut self) -> Self {
        self.is_link = true;
        self
    }
}

impl egui::Widget for Divider<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let (sense, kind) = match self.is_link {
            true => (egui::Sense::click(), egui::WidgetType::Link),
            false => (egui::Sense::hover(), egui::WidgetType::Label),
        };
        let name = egui::WidgetText::from(self.name).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            ui.available_width(),
            egui::TextStyle::Body,
        );
        let height = name.size().y.max(ui.spacing().interact_size.y);
        let size = egui::vec2(ui.available_width(), height);
        let (place, mut response) = ui.allocate_exact_size(size, sense);
        response.widget_info(|| egui::WidgetInfo::labeled(kind, true, self.name));
        let color = match self.is_link && (response.hovered() || response.has_focus()) {
            true => HOVERED.color,
            false => text::QUIET,
        };
        let start = egui::Align2::LEFT_CENTER.anchor_size(place.left_center(), name.size());
        ui.painter().galley(start.min, name, color);
        let line = start.right() + space::MEDIUM..=place.right();
        if !line.is_empty() {
            let stroke = egui::Stroke::new(1.0, surface::BORDER);
            ui.painter().hline(line, place.center().y, stroke);
        }
        if self.is_link {
            response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        response
    }
}

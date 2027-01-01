//! A row in the lists of the pipeline panel, for a step or a module.

use bevy_egui::egui;

use crate::ui::theme::{ERROR, Icon, PRIMARY};

/// A row with the name of a step or a module, which selects it. While a module is selected, the
/// rows of what uses it are highlighted.
#[must_use = "it is only drawn once it is added to a `Ui`"]
pub(super) struct Row<'a> {
    label: String,
    is_off: bool,
    has_failed: bool,
    is_selected: bool,
    used: Option<&'a str>,
}

impl<'a> Row<'a> {
    pub(super) fn new(label: String) -> Self {
        Self {
            label,
            is_off: false,
            has_failed: false,
            is_selected: false,
            used: None,
        }
    }

    /// Dims the row if what it is for is switched off. Nothing is then said of a failure.
    pub(super) fn off(mut self, is_off: bool) -> Self {
        self.is_off = is_off;
        self
    }

    /// Marks the row if something is wrong with what it is for.
    pub(super) fn failed(mut self, has_failed: bool) -> Self {
        self.has_failed = has_failed;
        self
    }

    pub(super) fn selected(mut self, is_selected: bool) -> Self {
        self.is_selected = is_selected;
        self
    }

    /// Highlights the row if it uses a selected module, whose name is `used`.
    pub(super) fn using(mut self, used: Option<&'a str>) -> Self {
        self.used = used;
        self
    }
}

impl egui::Widget for Row<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let text = match (self.is_off, self.has_failed) {
            (true, _) => egui::RichText::new(self.label).weak(),
            (false, true) => {
                egui::RichText::new(format!("{} {}", self.label, Icon::Failed.glyph()))
                    .color(ERROR.color)
            }
            (false, false) => egui::RichText::new(self.label),
        };
        let button = egui::Button::selectable(self.is_selected, text).truncate();
        let Some(used) = self.used else {
            return ui.add(button);
        };
        let row = ui.add(button.frame_when_inactive(true).fill(PRIMARY.soft_fill()));
        // Those who cannot see the colour are told too.
        let uses = format!("Uses {used}");
        ui.ctx()
            .accesskit_node_builder(row.id, |node| node.set_description(uses));
        row
    }
}

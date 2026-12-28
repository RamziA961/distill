//! Draws what may be wrong with the model, for the 3D view and the Export panel.

use bevy_egui::egui;

use crate::{
    ui::theme::{self, Icon, Tone},
    warnings::Warning,
};

/// Lists `warnings`. Pointing at one explains it.
pub fn list(ui: &mut egui::Ui, warnings: &[Warning]) {
    for warning in warnings {
        let text = format!("{} {}", Icon::Failed.glyph(), warning.text());
        let text = egui::RichText::new(text).color(theme::WARNING.color);
        ui.add(egui::Label::new(text).selectable(false))
            .on_hover_text(warning.hint());
    }
}

/// Lists `warnings` in a box of their own, for a panel. Pointing at one explains it.
pub fn boxed(ui: &mut egui::Ui, warnings: &[Warning]) {
    if warnings.is_empty() {
        return;
    }
    let texts: Vec<_> = warnings.iter().map(Warning::text).collect();
    let messages = texts.iter().zip(warnings);
    let messages = messages.map(|(text, warning)| (text.as_str(), warning.hint()));
    theme::messages(ui, Tone::Warning, messages);
}

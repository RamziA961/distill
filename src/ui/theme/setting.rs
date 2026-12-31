//! One setting on a page of them.

use bevy_egui::egui;

use super::{Icon, quiet, text};

/// A setting: its name on the left and the control that changes it on the right, with an
/// explanation below, and advice that is only shown while the pointer is over an icon. All but the
/// control can be left out, for example the name if a checkbox has its own:
/// `ui.add(Setting::new(slider).named("Detail").about("How fine it is.").hint("Start at 512."))`.
#[must_use = "it is only drawn once it is added to a `Ui`"]
pub struct Setting<'a, C> {
    control: C,
    name: Option<&'a str>,
    about: Option<&'a str>,
    hint: Option<&'a str>,
}

impl<'a, C: egui::Widget> Setting<'a, C> {
    pub fn new(control: C) -> Self {
        Self {
            control,
            name: None,
            about: None,
            hint: None,
        }
    }

    /// Puts `name` on the left, and the control on the right.
    pub fn named(mut self, name: &'a str) -> Self {
        self.name = Some(name);
        self
    }

    /// Explains the setting below it, in a line or two.
    pub fn about(mut self, about: &'a str) -> Self {
        self.about = Some(about);
        self
    }

    /// Adds an icon that shows `hint` while the pointer is over it. This is for advice on what to
    /// choose, and not for what the user must not miss.
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = Some(hint);
        self
    }
}

impl<C: egui::Widget> egui::Widget for Setting<'_, C> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let Self {
            control,
            name,
            about,
            hint,
        } = self;
        ui.vertical(|ui| {
            let control = ui.horizontal(|ui| {
                let name = name.map(|name| ui.label(name));
                if let Some(hint) = hint {
                    let icon = egui::RichText::new(Icon::Hint.glyph()).color(text::QUIET);
                    // Text that is selectable takes the pointer, and the hint would not show.
                    let icon = egui::Label::new(icon).selectable(false);
                    ui.add(icon).on_hover_text(hint);
                }
                let Some(name) = name else {
                    return ui.add(control);
                };
                // All controls end at the same place, whatever the length of their names.
                let right = egui::Layout::right_to_left(egui::Align::Center);
                let control = ui.with_layout(right, |ui| ui.add(control)).inner;
                control.labelled_by(name.id)
            });
            if let Some(about) = about {
                quiet(ui, about);
            }
            control.inner
        })
        .inner
    }
}

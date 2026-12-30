//! One setting on a page of them.

use bevy_egui::egui;

use super::quiet;

/// A setting: the control that changes it, with its name in front and an explanation below. Both
/// can be left out, for example the name if a checkbox has its own:
/// `ui.add(Setting::new(slider).named("Detail").about("How fine the grid is."))`.
#[must_use = "it is only drawn once it is added to a `Ui`"]
pub struct Setting<'a, C> {
    control: C,
    name: Option<&'a str>,
    about: Option<&'a str>,
}

impl<'a, C: egui::Widget> Setting<'a, C> {
    pub fn new(control: C) -> Self {
        Self {
            control,
            name: None,
            about: None,
        }
    }

    /// Puts `name` in front of the control.
    pub fn named(mut self, name: &'a str) -> Self {
        self.name = Some(name);
        self
    }

    /// Explains the setting below it.
    pub fn about(mut self, about: &'a str) -> Self {
        self.about = Some(about);
        self
    }
}

impl<C: egui::Widget> egui::Widget for Setting<'_, C> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let Self {
            control,
            name,
            about,
        } = self;
        ui.vertical(|ui| {
            let changed = match name {
                Some(name) => {
                    ui.horizontal(|ui| {
                        let label = ui.label(name);
                        ui.add(control).labelled_by(label.id)
                    })
                    .inner
                }
                None => ui.add(control),
            };
            if let Some(about) = about {
                quiet(ui, about);
            }
            changed
        })
        .inner
    }
}

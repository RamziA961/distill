//! The page for the user's settings. The website does not have it, because all settings are about
//! agents, which cannot reach that.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use distill_protocol::settings::{Settings, SettingsFile};

use crate::{dialog, keymap::Action};

/// The width of the page without its margins, in logical pixels.
const WIDTH: f32 = 400.0;
/// The limits that can be set for the open windows.
const WINDOWS: std::ops::RangeInclusive<usize> = 1..=32;

pub struct SettingsPlugin {
    pub file: SettingsFile,
}

impl Plugin for SettingsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Stored(self.file.clone()))
            .init_resource::<Page>()
            .add_systems(Update, open)
            .add_systems(EguiPrimaryContextPass, draw);
    }
}

/// The file with the settings.
#[derive(Resource)]
pub struct Stored(SettingsFile);

impl Stored {
    /// Whether agents can use the app. They cannot if the settings cannot be read, because the
    /// user may have turned them off.
    pub fn agents(&self) -> bool {
        self.0.read().is_ok_and(|settings| settings.agents)
    }
}

/// The page while it is open.
#[derive(Resource, Default)]
struct Page(Option<Edit>);

struct Edit {
    settings: Settings,
    /// The settings as they are in the file.
    written: Settings,
    /// Why the settings could not be read or written.
    error: Option<String>,
}

impl Edit {
    fn of(file: &SettingsFile) -> Self {
        let (settings, error) = match file.read() {
            Ok(settings) => (settings, None),
            // What the app does while it cannot read them.
            Err(error) => {
                let settings = Settings {
                    agents: false,
                    ..default()
                };
                (
                    settings,
                    Some(format!("The settings could not be read: {error}")),
                )
            }
        };
        Self {
            written: settings.clone(),
            settings,
            error,
        }
    }

    /// Writes the settings if they have changed.
    fn write(&mut self, file: &SettingsFile) {
        if self.settings == self.written {
            return;
        }
        self.error = (file.write(&self.settings).err())
            .map(|error| format!("The settings could not be saved: {error}"));
        // If this failed, it is only tried again after another change, and not in every frame.
        self.written = self.settings.clone();
    }
}

fn open(mut actions: MessageReader<Action>, mut page: ResMut<Page>, file: Res<Stored>) {
    if actions.read().any(|action| *action == Action::Settings) {
        page.0 = Some(Edit::of(&file.0));
    }
}

fn draw(mut contexts: EguiContexts, mut page: ResMut<Page>, file: Res<Stored>) -> Result {
    let Some(edit) = &mut page.0 else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let (closed, left) = dialog::modal(ctx, "settings", dialog::MARGIN + 4, |ui, _| {
        contents(ui, edit)
    });
    let close = closed || left;
    // A number that is being dragged is written once the drag ends.
    if close || !ctx.egui_is_using_pointer() {
        edit.write(&file.0);
    }
    if close {
        page.0 = None;
    }
    Ok(())
}

/// Draws the page, and returns whether it was closed.
fn contents(ui: &mut egui::Ui, edit: &mut Edit) -> bool {
    ui.set_width(WIDTH);
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
    ui.label(egui::RichText::new("Settings").size(15.0).strong());
    ui.add_space(6.0);
    ui.checkbox(&mut edit.settings.agents, "Let agents use distill");
    dialog::quiet(
        ui,
        "While this is off, no agent or script can use a window or open one.",
    );
    ui.add_space(6.0);
    ui.add_enabled_ui(edit.settings.agents, |ui| {
        ui.horizontal(|ui| {
            let label = ui.label("Most windows open at once");
            ui.add(egui::DragValue::new(&mut edit.settings.max_windows).range(WINDOWS))
                .labelled_by(label.id);
        });
        dialog::quiet(
            ui,
            "Agents cannot open another window once this many are open. Yours count too, but you \
             can always open more.",
        );
    });
    if let Some(error) = &edit.error {
        let error = egui::RichText::new(error).color(dialog::FAILED);
        ui.add(egui::Label::new(error).wrap());
    }
    ui.add_space(6.0);
    let row = egui::Layout::right_to_left(egui::Align::Center);
    ui.with_layout(row, |ui| dialog::main_button(ui, "Done"))
        .inner
}

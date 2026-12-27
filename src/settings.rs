//! The page for the user's settings. The website does not have it, because all settings are about
//! agents, which cannot reach that.

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use distill_protocol::settings::{Agents, Settings, SettingsFile};

use crate::{dialog, keymap::Action};

/// The size of the tabs and the settings next to them, in logical pixels. It is the same for
/// every tab, so that the page does not move when another is chosen.
const SIZE: egui::Vec2 = egui::vec2(560.0, 260.0);
/// The width of the tabs.
const TABS_WIDTH: f32 = 120.0;
/// The limits that can be set for the open windows. With 0, agents can only use the windows that
/// the user opens.
const WINDOWS: std::ops::RangeInclusive<usize> = 0..=32;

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
        self.0.read().is_ok_and(|settings| settings.agents.enabled)
    }
}

/// The page while it is open.
#[derive(Resource, Default)]
struct Page(Option<Edit>);

/// The groups of settings, each of which has a tab.
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Agents,
}

impl Tab {
    const ALL: [Self; 1] = [Self::Agents];

    fn name(self) -> &'static str {
        match self {
            Self::Agents => "Agents",
        }
    }
}

struct Edit {
    tab: Tab,
    settings: Settings,
    /// The settings as they are in the file.
    saved: Settings,
    /// The settings that could not be saved, which are not tried again in every frame.
    failed: Option<Settings>,
    /// Why the settings could not be read or written.
    error: Option<String>,
}

impl Edit {
    fn of(file: &SettingsFile) -> Self {
        let (settings, error) = match file.read() {
            Ok(settings) => (settings, None),
            // What the app does while it cannot read them.
            Err(error) => {
                let mut settings = Settings::default();
                settings.agents.enabled = false;
                (
                    settings,
                    Some(format!("The settings could not be read: {error}")),
                )
            }
        };
        Self {
            tab: Tab::Agents,
            saved: settings.clone(),
            failed: None,
            settings,
            error,
        }
    }

    /// Saves what the user has changed. What could not be saved is saved with the next change.
    fn save(&mut self, file: &SettingsFile) {
        if self.settings == self.saved || self.failed.as_ref() == Some(&self.settings) {
            return;
        }
        match file.change(&self.saved, &self.settings) {
            // Another window may have changed other settings.
            Ok(settings) => {
                self.saved = settings.clone();
                self.settings = settings;
                self.failed = None;
                self.error = None;
            }
            Err(error) => {
                self.failed = Some(self.settings.clone());
                self.error = Some(format!("The settings could not be saved: {error}"));
            }
        }
    }

    /// Saves what is left to save, and returns whether the page can close. It stays open for an
    /// error that the user has not seen yet.
    fn finish(&mut self, file: &SettingsFile) -> bool {
        let seen = self.error.is_some();
        self.failed = None;
        self.save(file);
        self.error.is_none() || seen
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
    if closed || left {
        if edit.finish(&file.0) {
            page.0 = None;
        }
    } else if !ctx.egui_is_using_pointer() {
        // A number that is being dragged is saved once the drag ends.
        edit.save(&file.0);
    }
    Ok(())
}

/// Draws the page, with its tabs on the left, and returns whether it was closed.
fn contents(ui: &mut egui::Ui, edit: &mut Edit) -> bool {
    ui.set_width(SIZE.x);
    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
    ui.label(egui::RichText::new("Settings").size(15.0).strong());
    ui.add_space(6.0);
    let top_down = egui::Layout::top_down(egui::Align::Min);
    ui.allocate_ui_with_layout(SIZE, egui::Layout::left_to_right(egui::Align::Min), |ui| {
        ui.set_min_height(SIZE.y);
        let tabs = egui::vec2(TABS_WIDTH, SIZE.y);
        ui.allocate_ui_with_layout(tabs, top_down.with_cross_justify(true), |ui| {
            ui.set_width(TABS_WIDTH);
            for tab in Tab::ALL {
                // The empty space after the name keeps it on the left of the wide button.
                let button = egui::Button::selectable(edit.tab == tab, tab.name())
                    .right_text("")
                    .min_size(egui::vec2(0.0, 28.0));
                if ui.add(button).clicked() {
                    edit.tab = tab;
                }
            }
        });
        ui.separator();
        ui.allocate_ui_with_layout(ui.available_size(), top_down, |ui| match edit.tab {
            Tab::Agents => agents(ui, &mut edit.settings.agents),
        });
    });
    if let Some(error) = &edit.error {
        let error = egui::RichText::new(error).color(dialog::FAILED);
        ui.add(egui::Label::new(error).wrap());
    }
    let row = egui::Layout::right_to_left(egui::Align::Center);
    ui.with_layout(row, |ui| dialog::main_button(ui, "Done"))
        .inner
}

/// The settings about agents.
fn agents(ui: &mut egui::Ui, settings: &mut Agents) {
    ui.checkbox(&mut settings.enabled, "Let agents use distill");
    dialog::quiet(
        ui,
        "While this is off, no agent or script can use a window or open one.",
    );
    ui.add_space(6.0);
    ui.add_enabled_ui(settings.enabled, |ui| {
        ui.horizontal(|ui| {
            // A limit that was written into the file by hand stays, even if it is higher.
            let label = ui.label("Most windows open at once");
            ui.add(
                egui::DragValue::new(&mut settings.max_windows)
                    .range(WINDOWS)
                    .clamp_existing_to_range(false),
            )
            .labelled_by(label.id);
        });
        dialog::quiet(
            ui,
            "Agents cannot open another window once this many are open. Yours count too, but you \
             can always open more.",
        );
    });
}

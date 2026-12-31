//! The page for the user's settings. On the website it has none about agents, because they cannot
//! reach that.

use bevy::{ecs::system::SystemParam, prelude::*, render::renderer::RenderAdapter};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use distill_bevy::BrickBudget;
use distill_gpu::{CardMemory, card_memory};
use distill_settings::{Agents, Grid, Settings};

use crate::{
    action::Action,
    settings::Stored,
    ui::{
        dialog,
        theme::{self, Button, Setting, StepSlider, Tone, space},
    },
};

mod memory;

/// The size of the tabs and the settings next to them, in logical pixels. It is the same for
/// every tab, so that the page does not move when another is chosen.
const SIZE: egui::Vec2 = egui::vec2(560.0, 260.0);
/// The width of the tabs.
const TABS_WIDTH: f32 = 120.0;
/// The limits that can be set for the open windows. With 0, agents can only use the windows that
/// the user opens.
const WINDOWS: std::ops::RangeInclusive<usize> = 0..=32;

/// How to choose the detail of the grid.
const DETAIL_HINT: &str = "Too low: thin parts and small details get lost.
Too high: changes take seconds, and other programs may run out of graphics memory.

Start at 512, and go up if thin parts are missing. Each step takes about four times the memory.";

/// Adds the page for the settings, which needs the [`SettingsPlugin`](crate::settings::SettingsPlugin).
pub struct SettingsPagePlugin;

impl Plugin for SettingsPagePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Page>()
            .add_systems(Update, open)
            .add_systems(EguiPrimaryContextPass, draw);
    }
}

/// The page while it is open.
#[derive(Resource, Default)]
struct Page(Option<Edit>);

/// The groups of settings, each of which has a tab.
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Grid,
    Agents,
}

impl Tab {
    /// The tabs that the page has, of which the first is open at first.
    const ALL: &[Self] = match cfg!(target_family = "wasm") {
        true => &[Self::Grid],
        false => &[Self::Grid, Self::Agents],
    };

    fn name(self) -> &'static str {
        match self {
            Self::Grid => "Grid",
            Self::Agents => "Agents",
        }
    }
}

struct Edit {
    tab: Tab,
    settings: Settings,
    /// The settings as they are stored.
    saved: Settings,
    /// The settings that could not be saved, which are not tried again in every frame.
    failed: Option<Settings>,
    /// Why the settings could not be read or written.
    error: Option<String>,
}

impl Edit {
    fn of(stored: &Stored) -> Self {
        let (settings, error) = match stored.read() {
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
            tab: Tab::ALL[0],
            saved: settings.clone(),
            failed: None,
            settings,
            error,
        }
    }

    /// Saves what the user has changed. What could not be saved is saved with the next change.
    fn save(&mut self, stored: &mut ResMut<Stored>) {
        if self.settings == self.saved || self.failed.as_ref() == Some(&self.settings) {
            return;
        }
        match stored.change(&self.saved, &self.settings) {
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
    fn finish(&mut self, stored: &mut ResMut<Stored>) -> bool {
        let seen = self.error.is_some();
        self.failed = None;
        self.save(stored);
        self.error.is_none() || seen
    }
}

fn open(mut actions: MessageReader<Action>, mut page: ResMut<Page>, stored: Res<Stored>) {
    if actions.read().any(|action| *action == Action::Settings) {
        page.0 = Some(Edit::of(&stored));
    }
}

fn draw(
    mut contexts: EguiContexts,
    mut page: ResMut<Page>,
    mut stored: ResMut<Stored>,
    card: Card,
) -> Result {
    let Some(edit) = &mut page.0 else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let (closed, left) = dialog::modal(ctx, "settings", |ui, _| contents(ui, edit, &card));
    if closed || left {
        if edit.finish(&mut stored) {
            page.0 = None;
        }
    } else if !ctx.egui_is_using_pointer() {
        // A number that is being dragged is saved once the drag ends.
        edit.save(&mut stored);
    }
    Ok(())
}

/// Draws the page, with its tabs on the left, and returns whether it was closed.
fn contents(ui: &mut egui::Ui, edit: &mut Edit, card: &Card) -> bool {
    ui.set_width(SIZE.x);
    theme::spaced(ui);
    theme::title(ui, "Settings");
    ui.add_space(space::MEDIUM);
    let top_down = egui::Layout::top_down(egui::Align::Min);
    ui.allocate_ui_with_layout(SIZE, egui::Layout::left_to_right(egui::Align::Min), |ui| {
        ui.set_min_height(SIZE.y);
        let tabs = egui::vec2(TABS_WIDTH, SIZE.y);
        ui.allocate_ui_with_layout(tabs, top_down.with_cross_justify(true), |ui| {
            ui.set_width(TABS_WIDTH);
            for &tab in Tab::ALL {
                if theme::tab(ui, edit.tab == tab, tab.name()) {
                    edit.tab = tab;
                }
            }
        });
        ui.separator();
        ui.allocate_ui_with_layout(ui.available_size(), top_down, |ui| match edit.tab {
            Tab::Grid => {
                grid(ui, &mut edit.settings.grid, card.details());
                ui.add_space(space::LARGE);
                memory::show(ui, card.memory());
            }
            Tab::Agents => agents(ui, &mut edit.settings.agents),
        });
    });
    if let Some(error) = &edit.error {
        theme::message(ui, Tone::Error, error);
    }
    let row = egui::Layout::right_to_left(egui::Align::Center);
    ui.with_layout(row, |ui| ui.add(Button::primary("Done")).clicked())
        .inner
}

/// What the page has to know about the graphics card.
#[derive(SystemParam)]
struct Card<'w> {
    budget: Res<'w, BrickBudget>,
    adapter: Option<Res<'w, RenderAdapter>>,
}

impl Card<'_> {
    /// The details that a model usually has room for. In a browser these are all of them, because it
    /// does not say how much memory there is.
    fn details(&self) -> &'static [u32] {
        let all = &Grid::DETAILS;
        if cfg!(target_family = "wasm") {
            return all;
        }
        let most = self.budget.usual_resolution();
        &all[..all.partition_point(|detail| *detail <= most).max(1)]
    }

    /// The memory as it is now, if it is known.
    fn memory(&self) -> Option<CardMemory> {
        card_memory(self.adapter.as_deref()?)
    }
}

/// The settings about the grid, whose detail can be one of `details`.
fn grid(ui: &mut egui::Ui, settings: &mut Grid, details: &[u32]) {
    let detail = StepSlider::new(&mut settings.detail, details);
    ui.add(
        Setting::new(detail)
            .named("Detail")
            .about("A finer grid keeps thinner parts, but takes more memory and time.")
            .hint(DETAIL_HINT),
    );
    if let Some(last) = details.last()
        && details.len() < Grid::DETAILS.len()
    {
        ui.add_space(space::MEDIUM);
        theme::quiet(
            ui,
            &format!("Most models would not fit on this graphics card with more than {last}."),
        );
    }
}

/// The settings about agents.
fn agents(ui: &mut egui::Ui, settings: &mut Agents) {
    let enabled = egui::Checkbox::new(&mut settings.enabled, "Let agents use distill");
    ui.add(
        Setting::new(enabled)
            .about("While this is off, no agent or script can use a window or open one."),
    );
    ui.add_space(space::MEDIUM);
    // A limit that was written into the file by hand stays, even if it is higher.
    let windows = egui::DragValue::new(&mut settings.max_windows)
        .range(WINDOWS)
        .clamp_existing_to_range(false);
    let windows = Setting::new(windows)
        .named("Most windows open at once")
        .about(
            "Agents cannot open another window once this many are open. Yours count too, but you \
             can always open more.",
        );
    ui.add_enabled(settings.enabled, windows);
}

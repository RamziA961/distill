//! Tests the page for the settings.

use std::sync::Arc;

use bevy::window::WindowFocused;
use distill_bevy::{BrickBudget, VoxelResolution};
use distill_local::settings::SettingsFile;
use distill_settings::{Settings, SettingsPlace};

use super::*;
use crate::{
    settings::SettingsPlugin,
    ui::{settings::SettingsPagePlugin, theme::Icon},
};

const AGENTS: &str = "Let agents use distill";

/// The app with its settings in a folder of its own, and the page open at those for agents.
fn opened(name: &str) -> (TestApp, SettingsFile) {
    let file = SettingsFile::at(folder(name).join("settings.json"));
    let mut app = TestApp::build(None, no_gpu());
    let place = Arc::new(file.clone());
    app.add_plugins((SettingsPlugin { place }, SettingsPagePlugin));
    let mut app = TestApp::start(app);
    app.click(Icon::Settings.glyph());
    app.click("Agents");
    assert!(app.shows(AGENTS));
    (app, file)
}

#[test]
fn turning_off_agents_is_saved_at_once_and_shown_where_they_are_connected() {
    let (mut app, file) = opened("settings-off");
    app.click(AGENTS);
    let mut expected = Settings::default();
    expected.agents.enabled = false;
    assert_eq!(file.read().unwrap(), expected);
    app.click("Done");
    assert!(!app.shows(AGENTS));
    app.click(Icon::Agent.glyph());
    assert!(app.shows("Agents are turned off in the settings, so none can use distill now."));
}

#[test]
fn a_change_in_another_window_is_kept_and_shown() {
    let (mut app, file) = opened("settings-elsewhere");
    let mut expected = Settings::default();
    expected.agents.max_windows = 9;
    file.change(&Settings::default(), &expected).unwrap();
    app.click(AGENTS);
    expected.agents.enabled = false;
    assert_eq!(file.read().unwrap(), expected);
    app.settle();
    let drawn = app.drawn();
    let field = drawn.query_all_by_role(Role::SpinButton).next().unwrap();
    assert_eq!(field.0.numeric_value(), Some(9.0));
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.shows(AGENTS));
    assert_eq!(file.read().unwrap(), expected);
}

#[test]
fn looking_at_the_settings_does_not_change_them() {
    let (mut app, file) = opened("settings-looking");
    app.click("Done");
    let mut high = Settings::default();
    high.agents.max_windows = 50;
    file.change(&Settings::default(), &high).unwrap();
    app.click(Icon::Settings.glyph());
    app.settle();
    app.click("Done");
    assert_eq!(file.read().unwrap(), high);
}

#[test]
fn a_change_that_could_not_be_saved_is_not_lost() {
    let (mut app, file) = opened("settings-failed");
    // A folder in the place of the lock keeps the settings from being saved.
    let obstacle = folder("settings-failed").join("settings.lock");
    std::fs::create_dir_all(&obstacle).unwrap();
    app.click(AGENTS);
    app.settle();
    assert_eq!(file.read().unwrap(), Settings::default());
    std::fs::remove_dir(&obstacle).unwrap();
    app.click("Done");
    assert!(!app.shows(AGENTS));
    assert!(!file.read().unwrap().agents.enabled);
}

fn detail(app: &TestApp) -> u32 {
    app.app.world().resource::<VoxelResolution>().0
}

#[test]
fn the_grid_has_the_detail_that_is_set_in_any_window() {
    let (mut app, file) = opened("settings-detail");
    assert_eq!(detail(&app), 512);
    app.click("Grid");
    let drawn = app.drawn();
    let mut slider = drawn.get_by_role(Role::Slider).0.bounding_box().unwrap();
    // The coarsest is at its left end.
    slider.x1 = slider.x0 + 2.0;
    app.click_in(slider);
    let mut expected = Settings::default();
    expected.grid.detail = 64;
    assert_eq!(file.read().unwrap(), expected);
    assert_eq!(detail(&app), 64);
    assert!(app.shows("64"));

    let before = expected.clone();
    expected.grid.detail = 256;
    file.change(&before, &expected).unwrap();
    app.settle();
    assert_eq!(detail(&app), 64);
    let world = app.app.world_mut();
    let mut windows = world.query_filtered::<Entity, With<PrimaryWindow>>();
    let window = windows.single(world).unwrap();
    world.write_message(WindowFocused {
        window,
        focused: true,
    });
    app.settle();
    assert_eq!(detail(&app), 256);
}

/// Gives the app a budget of `gib` GiB for each field, as a graphics card of some size does.
fn set_budget(app: &mut TestApp, gib: u64) {
    app.app.insert_resource(BrickBudget(gib << 30));
    app.settle();
}

#[test]
fn the_slider_ends_at_what_the_graphics_card_can_hold() {
    const LIMITED: &str = "Most models would not fit on this graphics card with more than 1024.";
    let (mut app, _) = opened("settings-card");
    app.click("Grid");
    for (gib, finest) in [(1, 1024), (2, 2048)] {
        set_budget(&mut app, gib);
        let drawn = app.drawn();
        let mut slider = drawn.get_by_role(Role::Slider).0.bounding_box().unwrap();
        slider.x0 = slider.x1 - 2.0;
        app.click_in(slider);
        assert_eq!(detail(&app), finest);
        assert_eq!(app.shows(LIMITED), finest == 1024);
    }
    // What was set with another card stays.
    set_budget(&mut app, 1);
    assert!(app.shows(LIMITED) && app.shows("2048"));
    assert_eq!(detail(&app), 2048);
}

#[test]
fn the_memory_bar_says_when_nothing_is_known() {
    let (mut app, _) = opened("settings-memory");
    app.click("Grid");
    let unknown = "Not available, because the graphics card does not say how much there is.";
    assert!(app.shows(unknown));
}

#[test]
fn pointing_at_the_icon_by_the_detail_says_how_to_choose_it() {
    let (mut app, _) = opened("settings-hint");
    app.click("Grid");
    let advice = |app: &TestApp| {
        let drawn = app.drawn();
        let mut found = drawn.query_all_by_label_contains("Start at 512");
        found.next().is_some()
    };
    assert!(!advice(&app));
    let icon = app.drawn().get_by_label(Icon::Hint.glyph()).0;
    let place = icon.bounding_box().unwrap();
    let at = egui::pos2(place.x0 as f32 + 4.0, place.y0 as f32 + 4.0);
    // A hint never opens if the pointer comes to rest within a tenth of a second of a click.
    let clicked = Instant::now();
    app.run_until(|_| clicked.elapsed() > Duration::from_millis(200));
    app.send(egui::Event::PointerMoved(at));
    // It takes a moment to open.
    app.run_until(|app| advice(app));
}

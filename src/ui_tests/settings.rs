//! Tests the page for the settings.

use bevy_egui::egui;
use distill_protocol::settings::{Settings, SettingsFile};

use super::{TestApp, folder, no_gpu};
use crate::{editor::Icon, settings::SettingsPlugin};

const AGENTS: &str = "Let agents use distill";

/// The app with its settings in a folder of its own, and the page open.
fn opened(name: &str) -> (TestApp, SettingsFile) {
    let file = SettingsFile::at(folder(name).join("settings.json"));
    let mut app = TestApp::build(None, no_gpu());
    app.add_plugins(SettingsPlugin { file: file.clone() });
    let mut app = TestApp::start(app);
    app.click(Icon::Settings.glyph());
    assert!(app.shows(AGENTS));
    (app, file)
}

#[test]
fn turning_off_agents_is_saved_at_once_and_shown_where_they_are_connected() {
    let (mut app, file) = opened("settings-off");
    app.click(AGENTS);
    let expected = Settings {
        agents: false,
        ..Default::default()
    };
    assert_eq!(file.read().unwrap(), expected);
    app.click("Done");
    assert!(!app.shows(AGENTS));
    app.click(Icon::Agent.glyph());
    assert!(app.shows("Agents are turned off in the settings, so none can use distill now."));
}

#[test]
fn settings_are_not_written_unless_they_change() {
    let (mut app, file) = opened("settings-same");
    // Another window changes them while the page is open here.
    let elsewhere = Settings {
        agents: true,
        max_windows: 9,
    };
    file.write(&elsewhere).unwrap();
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.shows(AGENTS));
    assert_eq!(file.read().unwrap(), elsewhere);
}

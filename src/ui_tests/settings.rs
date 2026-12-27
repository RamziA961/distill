//! Tests the page for the settings.

use distill_protocol::settings::{Settings, SettingsFile};

use super::*;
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

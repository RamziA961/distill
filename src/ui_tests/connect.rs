//! Tests the page that explains how to connect an agent.

use bevy_egui::egui;

use super::TestApp;
use crate::ui::editor::Icon;

const TITLE: &str = "Connect an agent";

fn opened() -> TestApp {
    let mut app = TestApp::new(None);
    assert!(!app.shows(TITLE));
    app.click(Icon::Agent.glyph());
    assert!(app.shows(TITLE));
    app
}

#[test]
fn the_page_opens_from_the_top_bar_and_closes() {
    let mut app = opened();
    app.click("Done");
    assert!(!app.shows(TITLE));
    app.click(Icon::Agent.glyph());
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.shows(TITLE));
}

#[test]
fn a_copied_text_is_marked_until_the_page_opens_again() {
    let mut app = opened();
    app.click("Copy the settings");
    assert!(app.shows("Copied"));
    app.click("Copy the request");
    assert!(app.shows("Copied") && app.shows("Copy the settings"));
    app.click("Done");
    app.click(Icon::Agent.glyph());
    assert!(!app.shows("Copied"));
}

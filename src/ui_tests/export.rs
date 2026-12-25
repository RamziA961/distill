//! The Export panel, up to where the result is read back from the GPU.

use super::*;
use crate::files::scripted::{answer_next, suggested};

#[test]
fn nothing_is_exported_without_an_object() {
    let mut app = TestApp::new(None);
    app.press(egui::Key::E, CTRL);
    let drawn = app.drawn();
    assert!(drawn.get_by_label("No object is open").0.is_disabled());
}

#[test]
fn the_panel_opens_picks_a_format_and_closes() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    assert!(!app.shows("Export STL…"));
    app.click("Export…");
    assert!(app.shows("Export STL…"));
    app.click("OBJ");
    assert!(app.shows("Export OBJ…"));
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.shows("Export OBJ…"));
    // What was picked is kept.
    app.click("Export…");
    assert!(app.shows("Export OBJ…"));
}

#[test]
fn cancelling_where_to_export_goes_back_to_the_panel() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click("Export…");
    app.click("OBJ");
    answer_next(None);
    app.click("Export OBJ…");
    let name = suggested().expect("a dialog opened");
    assert!(name.ends_with(".obj"), "{name}");
    assert!(app.shows("Export OBJ…"));
}

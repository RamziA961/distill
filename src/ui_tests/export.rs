//! Tests the Export panel, up to the point where the result is read back from the GPU.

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
    app.click("Export");
    assert!(app.shows("Export STL…"));
    app.click("OBJ");
    assert!(app.shows("Export OBJ…"));
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.shows("Export OBJ…"));
    // What was picked is kept.
    app.click("Export");
    assert!(app.shows("Export OBJ…"));
}

#[test]
fn only_meshes_can_have_sharp_edges() {
    const LIST: &str = "Standard";
    let shows_list = |app: &TestApp| {
        let drawn = app.drawn();
        let mut lists = drawn.query_all_by_role(Role::ComboBox);
        lists.any(|list| list.0.value().as_deref() == Some(LIST))
    };
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click("Export");
    assert_eq!(shows_list(&app), crate::output::OFFERS_SHARP_EDGES);
    app.click("PNG slices");
    assert!(!shows_list(&app));
}

#[test]
fn cancelling_where_to_export_goes_back_to_the_panel() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click("Export");
    app.click("OBJ");
    answer_next(None);
    app.click("Export OBJ…");
    let name = suggested().expect("a dialog opened");
    assert!(name.ends_with(".obj"), "{name}");
    assert!(app.shows("Export OBJ…"));
}

/// The list is on top of the panel and extends past its edge. Using it must not count as a click
/// outside the panel.
#[test]
fn the_panel_stays_open_while_its_list_is_used() {
    const BUTTON: &str = "Export slices…";
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click("Export");
    app.click("PNG slices");
    let open_list = |app: &mut TestApp, shown: &str| {
        let place = {
            let drawn = app.drawn();
            let mut lists = drawn.query_all_by_role(Role::ComboBox);
            let list = lists.find(|list| list.0.value().as_deref() == Some(shown));
            list.unwrap().0.bounding_box().unwrap()
        };
        app.click_in(place);
        assert!(app.shows("Absolute distance"), "the list is open");
    };
    open_list(&mut app, "Occupancy");
    app.click("Max surface projection");
    assert!(app.shows(BUTTON), "one was picked");

    open_list(&mut app, "Max surface projection");
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.shows(BUTTON), "only the list was left");
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.shows(BUTTON));
}

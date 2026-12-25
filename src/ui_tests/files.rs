//! Opening and saving, and what is asked about unsaved changes.

use super::*;
use crate::{
    editor::Icon,
    files::scripted::{answer_next, suggested},
};

const COW: &str = "cow.distill.ron — distill";

#[test]
fn an_object_opens_from_the_menu() {
    let mut app = TestApp::new(None);
    app.click("File");
    answer_next(Some(cow()));
    app.click("Open… Ctrl+O");
    assert_eq!(app.title(), COW);
    assert!(app.shows(&format!("{} 1. grow", Icon::Script.glyph())));
}

#[test]
fn cancelling_a_dialog_changes_nothing() {
    let mut app = edited();
    let title = app.title();
    answer_next(None);
    app.press(egui::Key::S, CTRL);
    assert_eq!(app.title(), title);
    assert!(!app.shows("OK"));

    let mut app = TestApp::new(Some(First::File(cow())));
    answer_next(None);
    app.press(egui::Key::O, CTRL);
    assert_eq!(app.title(), COW);
    assert!(!app.shows("OK"));
}

#[test]
fn a_new_object_is_saved_where_picked_then_there_again() {
    let dir = folder("save");
    let file = dir.join("mine.distill.ron");
    let mut app = edited();
    answer_next(Some(file.clone()));
    app.press(egui::Key::S, CTRL);
    assert_eq!(suggested().as_deref(), Some("untitled.distill.ron"));
    assert_eq!(app.title(), "mine.distill.ron — distill");
    let first = std::fs::read_to_string(&file).unwrap();

    // With no answer given, a dialog would fail the test.
    add_step(&mut app);
    assert_eq!(app.title(), "mine.distill.ron * — distill");
    app.press(egui::Key::S, CTRL);
    assert_eq!(app.title(), "mine.distill.ron — distill");
    assert_ne!(std::fs::read_to_string(&file).unwrap(), first);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_that_cannot_be_read_is_told_of() {
    let mut app = TestApp::new(Some(First::File(cow())));
    let missing = std::env::temp_dir().join("distill-ui-no-such-file.distill.ron");
    answer_next(Some(missing.clone()));
    app.press(egui::Key::O, CTRL);
    assert!(app.shows(&format!("Could not open {}", missing.display())));
    app.click("OK");
    assert!(!app.shows("OK"));
    assert_eq!(app.title(), COW);

    // The next one opens as ever.
    answer_next(Some(cow()));
    app.press(egui::Key::O, CTRL);
    assert!(!app.shows("OK"));
}

#[test]
fn unsaved_changes_are_asked_about_before_another_object_opens() {
    let mut app = edited();
    let title = app.title();
    app.press(egui::Key::O, CTRL);
    app.click("Cancel");
    assert_eq!(app.title(), title);

    app.press(egui::Key::O, CTRL);
    answer_next(Some(cow()));
    app.click("Discard");
    assert_eq!(app.title(), COW);
}

#[test]
fn closing_the_window_asks_about_unsaved_changes() {
    let mut app = edited();
    app.close_window();
    // There is no file to save to without a dialog.
    assert!(!app.shows("Save"));
    app.click("Cancel");
    assert!(!app.quit);
    app.close_window();
    app.click("Discard");
    assert!(app.quit);

    let mut app = TestApp::new(Some(First::File(cow())));
    app.close_window();
    assert!(app.quit);
}

#[test]
fn saving_when_asked_saves_then_goes_on() {
    let dir = folder("ask");
    let file = dir.join("cow.distill.ron");
    let mut app = edited();
    answer_next(Some(file.clone()));
    app.press(egui::Key::S, CTRL);
    let before = std::fs::read_to_string(&file).unwrap();
    add_step(&mut app);
    app.close_window();
    assert!(!app.quit);
    app.click("Save");
    assert!(app.quit);
    assert_ne!(std::fs::read_to_string(&file).unwrap(), before);
    std::fs::remove_dir_all(dir).unwrap();
}

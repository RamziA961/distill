//! Tests opening and saving, and the questions about unsaved changes.

use super::*;
use crate::{
    files::scripted::{answer_later, answer_next, suggested},
    ui::editor::Icon,
};

const COW: &str = "cow.distill — distill";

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
    let file = dir.join("mine.distill");
    let mut app = edited();
    answer_next(Some(file.clone()));
    app.press(egui::Key::S, CTRL);
    assert_eq!(suggested().as_deref(), Some("untitled.distill"));
    assert_eq!(app.title(), "mine.distill — distill");
    let first = std::fs::read(&file).unwrap();

    // No answer is prepared, so a dialog would make the test fail.
    add_step(&mut app);
    assert_eq!(app.title(), "mine.distill * — distill");
    app.press(egui::Key::S, CTRL);
    assert_eq!(app.title(), "mine.distill — distill");
    assert_ne!(std::fs::read(&file).unwrap(), first);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_that_cannot_be_read_is_told_of() {
    let mut app = TestApp::new(Some(First::File(cow())));
    let missing = std::env::temp_dir().join("distill-ui-no-such-file.distill");
    answer_next(Some(missing.clone()));
    app.press(egui::Key::O, CTRL);
    assert!(app.shows(&format!("Could not open {}", missing.display())));
    app.click("OK");
    assert!(!app.shows("OK"));
    assert_eq!(app.title(), COW);

    // The next one opens as usual.
    answer_next(Some(cow()));
    app.press(egui::Key::O, CTRL);
    assert!(!app.shows("OK"));
}

#[test]
fn unsaved_changes_are_asked_about_before_another_object_opens() {
    let mut app = edited();
    let title = app.title();
    answer_next(Some(cow()));
    app.press(egui::Key::O, CTRL);
    app.click("Cancel");
    assert_eq!(app.title(), title);

    // No answer is prepared, so a dialog would make the test fail. There must only be the
    // question.
    answer_next(Some(cow()));
    app.press(egui::Key::O, CTRL);
    app.press(egui::Key::S, CTRL);
    app.press(egui::Key::O, CTRL);
    app.click("Discard");
    assert_eq!(app.title(), COW);
}

#[test]
fn closing_the_window_asks_about_unsaved_changes() {
    let mut app = edited();
    app.close_window();
    // Without a dialog, there is no file to save to.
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
    let file = dir.join("cow.distill");
    let mut app = edited();
    answer_next(Some(file.clone()));
    app.press(egui::Key::S, CTRL);
    let before = std::fs::read(&file).unwrap();
    add_step(&mut app);
    app.close_window();
    assert!(!app.quit);
    app.click("Save");
    assert!(app.quit);
    assert_ne!(std::fs::read(&file).unwrap(), before);
    std::fs::remove_dir_all(dir).unwrap();
}

/// If something is waiting for a save, it only continues if the save worked. Otherwise the
/// changes would be lost.
#[test]
fn a_save_that_fails_stops_what_waits_on_it() {
    let dir = folder("cannot-save");
    let mut app = edited();
    answer_next(Some(dir.join("mine.distill")));
    app.press(egui::Key::S, CTRL);
    add_step(&mut app);
    std::fs::remove_dir_all(dir).unwrap();
    app.close_window();
    app.click("Save");
    assert!(app.shows("OK"), "it is told of");
    assert!(!app.quit);
    app.click("OK");
    assert_eq!(app.title(), "mine.distill * — distill");
}

/// While the system's dialog is open, the app can still be used, and an agent can change the
/// object.
#[test]
fn changes_made_while_picking_a_file_are_asked_about() {
    let mut app = TestApp::new(Some(First::File(cow())));
    for answer in ["Cancel", "Discard"] {
        change_while_picking(&mut app, &cow());
        assert_eq!(app.title(), "cow.distill * — distill");
        app.click(answer);
    }
    assert_eq!(app.title(), COW);
    assert!(!app.shows("OK"));
}

/// The file was read when it was picked, which is before the changes were saved to it.
#[test]
fn the_open_file_picked_again_keeps_what_was_saved_when_asked() {
    let dir = folder("same-file");
    let file = dir.join("mine.distill");
    let mut app = edited();
    answer_next(Some(file.clone()));
    app.press(egui::Key::S, CTRL);
    let second = format!("{} 2. step 2", Icon::Script.glyph());
    assert!(!app.shows(&second));
    change_while_picking(&mut app, &file);
    app.click("Save");
    assert_eq!(app.title(), "mine.distill — distill");
    assert!(app.shows(&second));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Opens a dialog that will pick `path`, and adds a step while it is open. Continues until the
/// question appears.
fn change_while_picking(app: &mut TestApp, path: &Path) {
    let pick = answer_later(path.to_path_buf());
    app.press(egui::Key::O, CTRL);
    add_step(app);
    pick.send(()).unwrap();
    let start = std::time::Instant::now();
    while !app.shows("Discard") {
        assert!(start.elapsed().as_secs() < 10, "it is never asked");
        app.frame();
    }
    app.settle();
}

/// An agent or another program may write the file while the question is open.
#[test]
fn a_picked_file_is_opened_as_it_is_when_the_question_is_answered() {
    let dir = folder("written-since");
    let file = dir.join("mine.distill");
    let mut app = edited();
    answer_next(Some(file.clone()));
    app.press(egui::Key::S, CTRL);
    change_while_picking(&mut app, &file);
    std::fs::copy(cow(), &file).unwrap();
    app.click("Discard");
    assert!(app.shows(&format!("{} 1. grow", Icon::Script.glyph())));
    std::fs::remove_dir_all(dir).unwrap();
}

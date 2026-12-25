//! Editing the steps and their scripts.

use super::*;
use crate::files::scripted::answer_next;

const TYPED: &str = "typed_by_the_test";

fn first_step() -> String {
    format!("{} 1. step 1", Icon::Script.glyph())
}

#[test]
fn the_keys_undo_and_redo_a_step() {
    let mut app = edited();
    assert!(app.shows(&first_step()));
    app.press(egui::Key::Z, CTRL);
    assert!(!app.shows(&first_step()));
    app.press(egui::Key::Z, CTRL | egui::Modifiers::SHIFT);
    assert!(app.shows(&first_step()));
}

#[test]
fn undoing_while_typing_undoes_the_typing_and_not_the_step() {
    let mut app = edited();
    let before = app.script();
    app.type_in_script(TYPED);
    app.settle();
    assert!(app.script().contains(TYPED));
    app.press(egui::Key::Z, CTRL);
    assert!(app.shows(&first_step()));
    assert_eq!(app.script(), before);
}

#[test]
fn saving_straight_after_typing_saves_what_was_typed() {
    let dir = folder("typed");
    let file = dir.join("typed.distill");
    let mut app = edited();
    answer_next(Some(file.clone()));
    app.type_in_script(TYPED);
    app.press(egui::Key::S, CTRL);
    // Opened again, as the file is packed.
    let app = TestApp::new(Some(First::File(file)));
    assert!(app.script().contains(TYPED));
    std::fs::remove_dir_all(dir).unwrap();
}

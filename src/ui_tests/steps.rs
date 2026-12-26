//! Editing the steps and their scripts.

use strum::IntoEnumIterator;

use super::*;
use crate::{files::scripted::answer_next, ready_made::READY_MADE};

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

const NONE: egui::Modifiers = egui::Modifiers::NONE;

/// Every step can be found by its title and added with Enter.
#[test]
fn every_step_there_is_can_be_searched_for_and_added() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    let ready_made = READY_MADE.iter().map(|step| step.step_name());
    let built_in = distill_protocol::Operation::iter()
        .map(|operation| crate::operation::from_client(operation).name().to_string());
    for (index, name) in ready_made.chain(built_in).enumerate() {
        app.click(ADD_STEP);
        app.send(egui::Event::Text(name.clone()));
        app.settle();
        app.press(egui::Key::Enter, NONE);
        assert!(!app.shows(BLANK), "the window is still open after {name}");
        let step = format!(" {}. {name}", index + 1);
        let listed = [Icon::Script, Icon::BuiltIn]
            .iter()
            .any(|icon| app.shows(&format!("{}{step}", icon.glyph())));
        assert!(listed, "{name} was not added");
    }
}

#[test]
fn the_step_window_is_left_without_adding_one() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click(ADD_STEP);
    assert!(app.shows("Hollow") && app.shows("Twist"));
    app.send(egui::Event::Text("resin".to_string()));
    app.settle();
    assert!(app.shows("Drain hole") && !app.shows("Twist"));
    app.press(egui::Key::Escape, NONE);
    assert!(!app.shows("Drain hole"));
    assert!(!app.title().contains(" * "), "{}", app.title());
}

#[test]
fn the_arrows_pick_and_a_click_adds() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click(ADD_STEP);
    app.press(egui::Key::ArrowRight, NONE);
    app.press(egui::Key::ArrowRight, NONE);
    app.press(egui::Key::ArrowLeft, NONE);
    app.press(egui::Key::Enter, NONE);
    let nth = |n: usize| format!("{} 1. {}", Icon::Script.glyph(), READY_MADE[n].step_name());
    assert!(app.shows(&nth(1)));
    app.press(egui::Key::Z, CTRL);
    app.click(ADD_STEP);
    app.click("Flat base");
    assert!(app.shows(&nth(2)));
}

/// A step's values start from the model as last measured, or the box while it is empty.
#[test]
fn a_ready_made_step_starts_at_the_models_size() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click(ADD_STEP);
    app.click("Hollow");
    let started = app.script();
    assert!(started.contains("thickness: f32 = 0.04;"), "{started}");
}

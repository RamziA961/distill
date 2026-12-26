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
    for name in ready_made.chain(built_in) {
        app.click(ADD_STEP);
        app.send(egui::Event::Text(name.clone()));
        app.settle();
        app.press(egui::Key::Enter, NONE);
        assert!(!app.shows(BLANK), "the window is still open after {name}");
        let step = format!(" 1. {name}");
        let listed = [Icon::Script, Icon::BuiltIn]
            .iter()
            .any(|icon| app.shows(&format!("{}{step}", icon.glyph())));
        assert!(listed, "{name} was not added");
        // Nothing is measured with no GPU, but an empty object's size is its box's.
        app.press(egui::Key::Z, CTRL);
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
    let first = |name: &str| format!("{} 1. {name}", Icon::Script.glyph());
    assert!(app.shows(&first(&READY_MADE[1].step_name())));
    app.press(egui::Key::Z, CTRL);
    app.click(ADD_STEP);
    app.click("Flat base");
    assert!(app.shows(&first("flat base")));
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

/// What is under a dialog gets no keys: neither the step window's nor the app's.
#[test]
fn only_the_dialog_on_top_has_the_keys() {
    let mut app = edited();
    app.click(ADD_STEP);
    app.press(egui::Key::N, CTRL);
    assert!(
        !app.shows("Discard"),
        "a shortcut acted under the step window"
    );

    app.close_window();
    assert!(app.shows("Discard") && app.shows("Hollow"));
    app.press(egui::Key::Enter, NONE);
    assert!(
        app.shows("Hollow"),
        "Enter picked a step under the question"
    );
    app.press(egui::Key::Escape, NONE);
    assert!(!app.shows("Discard") && app.shows("Hollow"));

    // On top again, the keys are the step window's.
    app.click("Blank script");
    assert!(!app.shows("Hollow"));
    assert!(!app.quit);
}

#[test]
fn a_category_shows_its_steps_alone_and_a_search_looks_in_all() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click(ADD_STEP);
    app.click("Print");
    assert!(app.shows("Hollow") && !app.shows("Ball") && !app.shows("True distances"));
    app.click("Repair");
    assert!(app.shows("True distances") && !app.shows("Hollow"));
    app.send(egui::Event::Text("doughnut".to_string()));
    app.settle();
    assert!(app.shows("Torus") && !app.shows("True distances"));
}

/// Choices a script names are picked by name, and the step's value is set.
#[test]
fn a_choice_is_picked_from_a_list() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click(ADD_STEP);
    app.click("Cylinder");
    let place = |app: &TestApp, shown: &str| {
        let drawn = app.drawn();
        let mut lists = drawn.query_all_by_role(Role::ComboBox);
        let list = lists.find(|list| list.0.value().as_deref() == Some(shown))?;
        list.0.bounding_box()
    };
    // Its script tells what values it has once it has compiled.
    app.run_until(|app| place(app, "Union").is_some());
    app.click_in(place(&app, "Union").unwrap());
    app.click("Subtraction");
    assert!(place(&app, "Union").is_none() && place(&app, "Subtraction").is_some());
}

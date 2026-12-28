//! Tests the dialog that the app shows when it opens with nothing.

use super::*;
use crate::{files::scripted::answer_next, start::StartPlugin};

const TITLE: &str = "Welcome to distill";
const ASKS: &str = "How do you want to start?";

/// The app as it opens with nothing.
fn starting() -> TestApp {
    let mut app = TestApp::build(None, no_gpu());
    app.add_plugins(StartPlugin);
    let app = TestApp::start(app);
    assert!(app.shows(TITLE) && app.shows(ASKS));
    app
}

#[test]
fn a_blank_object_starts_from_its_card() {
    let mut app = starting();
    app.click("Start a blank object");
    assert!(!app.shows(TITLE));
    assert!(app.title().starts_with("untitled"), "{}", app.title());
}

/// If the user cancels the choice of a file, they can choose something else.
#[test]
fn an_object_or_a_mesh_opens_from_its_card() {
    let mesh = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/models/cow.obj");
    for (card, file) in [("Open an object", cow()), ("Import a mesh", mesh)] {
        let mut app = starting();
        answer_next(None);
        app.click(card);
        assert!(app.shows(TITLE));
        answer_next(Some(file));
        app.click(card);
        app.run_until(|app| !app.shows(TITLE));
        assert!(app.title().starts_with("cow"), "{}", app.title());
    }
}

#[test]
fn a_card_says_what_it_does_while_the_pointer_is_over_it() {
    let mut app = starting();
    for (card, about, can_be_used) in [
        ("Start a blank object", "Begin with nothing", true),
        ("See examples", "Coming soon", false),
    ] {
        let (place, is_disabled) = {
            let drawn = app.drawn();
            let card = drawn.get_by_label(card).0;
            (card.bounding_box().unwrap(), card.is_disabled())
        };
        assert_eq!(is_disabled, !can_be_used);
        let at = egui::pos2(place.x0 as f32 + 20.0, place.y0 as f32 + 20.0);
        app.send(egui::Event::PointerMoved(at));
        app.settle();
        let drawn = app.drawn();
        assert!(drawn.query_by_label_contains(about).is_some(), "{card}");
    }
}

/// The File menu has the same choices, so the dialog does not have to come back.
#[test]
fn the_dialog_can_be_closed() {
    let mut app = starting();
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.shows(TITLE));
    app.click("File");
    app.click("New Ctrl+N");
    assert!(app.title().starts_with("untitled"), "{}", app.title());
}

/// An agent can open an object while the dialog is shown.
#[test]
fn the_dialog_goes_when_something_else_opens_an_object() {
    let mut app = starting();
    app.app
        .world_mut()
        .write_message(crate::object::FileRequest(crate::object::FileCommand::New));
    app.settle();
    assert!(!app.shows(TITLE));
}

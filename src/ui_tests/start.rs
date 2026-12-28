//! Tests the dialog that the app shows when it opens with nothing.

use distill_bevy::FieldsUnavailable;

use super::*;
use crate::{
    files::scripted::{answer_next, suggested},
    object::examples::EXAMPLES,
    ui::start::StartPlugin,
};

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
    for (card, about) in [
        ("Start a blank object", "Begin with nothing"),
        ("See examples", "Open a finished object"),
    ] {
        let place = {
            let drawn = app.drawn();
            drawn.get_by_label(card).0.bounding_box().unwrap()
        };
        let at = egui::pos2(place.x0 as f32 + 20.0, place.y0 as f32 + 20.0);
        app.send(egui::Event::PointerMoved(at));
        app.settle();
        let drawn = app.drawn();
        assert!(drawn.query_by_label_contains(about).is_some(), "{card}");
    }
}

/// An example opens as a copy, so there is nothing to save yet, and saving asks where to.
#[test]
fn an_example_opens_as_a_copy() {
    for example in &EXAMPLES {
        let mut app = starting();
        app.click("See examples");
        app.click(example.title);
        assert!(!app.shows("Examples"));
        assert_eq!(app.title(), format!("{} — distill", example.name));
        answer_next(None);
        app.press(egui::Key::S, CTRL);
        let name = format!("{}.distill", example.name);
        assert_eq!(suggested(), Some(name));
    }
}

#[test]
fn the_examples_lead_back_to_the_other_ways_to_start() {
    let mut app = starting();
    for is_key in [true, false] {
        app.click("See examples");
        assert!(!app.shows(TITLE));
        match is_key {
            true => app.press(egui::Key::Escape, egui::Modifiers::NONE),
            false => app.click("Back"),
        }
        assert!(app.shows(TITLE));
    }
}

/// The File menu can open, start and import too, so the dialog does not have to come back.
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
        .write_message(crate::ui::object_window::FileRequest(
            crate::object::FileCommand::New,
        ));
    app.settle();
    assert!(!app.shows(TITLE));
}

/// Without this, the user would pick something to open and see an empty scene.
#[test]
fn a_gpu_that_cannot_show_models_is_told_at_the_start_and_when_opening() {
    let mut app = starting();
    let why = FieldsUnavailable::Unsupported("it lacks a feature".into());
    app.app.insert_resource(why);
    app.settle();
    assert!(app.shows("Cannot show models") && !app.shows(TITLE));
    app.click("OK");
    assert!(!app.shows("Cannot show models"));

    let command = distill_protocol::Command::Open {
        path: cow(),
        discard_unsaved: false,
    };
    let refused = crate::command::run(app.app.world_mut(), command).unwrap_err();
    assert!(
        refused.to_string().contains("it lacks a feature"),
        "{refused}"
    );
    assert!(app.title().starts_with("distill"), "{}", app.title());
}

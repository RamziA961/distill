//! Cutting and pasting from the menu of a field that is right-clicked.

use bevy::ecs::query::With;
use bevy_egui::{EguiContext, PrimaryEguiContext, egui};
use egui::accesskit::Role;
use kittest::Queryable;

use super::{CTRL, TestApp, edited};
use crate::clipboard::{ON_CLIPBOARD, send_to};

/// Picks `item` from the menu of the first field with `role`.
fn pick(app: &mut TestApp, role: Role, item: &str) {
    let drawn = app.drawn();
    let field = drawn.query_all_by_role(role).next().expect("it is drawn");
    let place = field.0.bounding_box().expect("it is on the screen");
    app.click_with(egui::PointerButton::Secondary, place);
    app.click(item);
}

/// What is selected stays so as the menu opens, though any click moves the cursor.
#[test]
fn a_script_is_cut_and_pasted_from_its_menu() {
    let mut app = edited();
    app.type_in_script("");
    let before = app.script();
    assert!(!before.is_empty());
    app.press(egui::Key::A, CTRL);
    pick(&mut app, Role::MultilineTextInput, "Cut");
    assert_eq!(app.script(), "");
    pick(&mut app, Role::MultilineTextInput, "Paste");
    app.run_until(|app| !app.script().is_empty());
    assert_eq!(app.script(), ON_CLIPBOARD);
    // As typing is taken back.
    app.press(egui::Key::Z, CTRL);
    app.press(egui::Key::Z, CTRL);
    assert_eq!(app.script(), before);
}

/// Pasted over what is selected, not beside it.
#[test]
fn pasting_replaces_what_is_selected() {
    let mut app = edited();
    app.type_in_script("");
    app.press(egui::Key::A, CTRL);
    pick(&mut app, Role::MultilineTextInput, "Paste");
    app.run_until(|app| app.script() == ON_CLIPBOARD);
}

/// What was asked for in one field does not go in the next one typed in.
#[test]
fn a_paste_that_comes_late_is_dropped() {
    let mut app = edited();
    app.type_in_script("");
    let before = app.script();
    let world = app.app.world_mut();
    let mut contexts = world.query_filtered::<&mut EguiContext, With<PrimaryEguiContext>>();
    let mut context = contexts.single_mut(world).expect("there is one window");
    // Drawn before the script, which would take what is left over.
    let name = egui::Id::new(("step's name", 0_usize));
    let paste = egui::Event::Paste(ON_CLIPBOARD.to_string());
    send_to(context.get_mut(), name, paste);
    app.settle();
    assert_eq!(app.script(), before);
}

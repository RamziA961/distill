//! Tests cutting and pasting from the menu that opens when a text field is right-clicked.

use bevy::ecs::query::With;
use bevy_egui::{EguiContext, PrimaryEguiContext, egui};
use egui::accesskit::Role;
use kittest::Queryable;

use super::{CTRL, TestApp, edited};
use crate::ui::clipboard::{ON_CLIPBOARD, send_to};

/// Picks `item` from the menu of the first field with `role`.
fn pick(app: &mut TestApp, role: Role, item: &str) {
    let drawn = app.drawn();
    let field = drawn.query_all_by_role(role).next().expect("it is drawn");
    let place = field.0.bounding_box().expect("it is on the screen");
    app.click_with(egui::PointerButton::Secondary, place);
    app.click(item);
}

/// The selection stays when the menu opens, even though any click moves the cursor.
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
    // This is undone in the same way as typing.
    app.press(egui::Key::Z, CTRL);
    app.press(egui::Key::Z, CTRL);
    assert_eq!(app.script(), before);
}

/// The pasted text replaces the selection, and is not added next to it.
#[test]
fn pasting_replaces_what_is_selected() {
    let mut app = edited();
    app.type_in_script("");
    app.press(egui::Key::A, CTRL);
    pick(&mut app, Role::MultilineTextInput, "Paste");
    app.run_until(|app| app.script() == ON_CLIPBOARD);
}

/// If the user moves to another field, text that was asked for in the first one is not pasted
/// there.
#[test]
fn a_paste_that_comes_late_is_dropped() {
    let mut app = edited();
    app.type_in_script("");
    let before = app.script();
    let world = app.app.world_mut();
    let mut contexts = world.query_filtered::<&mut EguiContext, With<PrimaryEguiContext>>();
    let mut context = contexts.single_mut(world).expect("there is one window");
    // This is drawn before the script, which would otherwise take what is left over.
    let name = egui::Id::new(("step's name", 0_usize));
    let paste = egui::Event::Paste(ON_CLIPBOARD.to_string());
    send_to(context.get_mut(), name, paste);
    app.settle();
    assert_eq!(app.script(), before);
}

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
    app.click("Print");
    app.click("Flat base");
    assert!(app.shows(&first("flat base")));
}

/// A step's values start from the model as last measured, or the box while it is empty.
#[test]
fn a_ready_made_step_starts_at_the_models_size() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click(ADD_STEP);
    app.click("Print");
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
    assert!(app.shows("Remove crumbs"));
    app.send(egui::Event::Text("doughnut".to_string()));
    app.settle();
    assert!(app.shows("Torus") && !app.shows("True distances"));
}

fn set_value(app: &mut TestApp, name: &str, value: f64) {
    let values = vec![distill_protocol::NewValue {
        step: 0,
        name: name.to_string(),
        value,
    }];
    let set = crate::command::Command::SetValue { values };
    run(app, set);
}

fn run(app: &mut TestApp, command: crate::command::Command) {
    crate::command::run(app.app.world_mut(), command).unwrap();
    app.settle();
}

/// What was typed and has not gone in yet is neither lost nor put over the value.
#[test]
fn a_value_set_while_typing_keeps_what_was_typed() {
    let mut app = edited();
    let before = app.script();
    app.type_in_script(&format!("// {TYPED}\n"));
    set_value(&mut app, "radius", 0.75);
    let script = app.script();
    assert!(script.contains("radius: f32 = 0.75;"), "{script}");
    assert!(script.contains(TYPED), "{script}");
    // Not by the key, which is the text field's while it is typed in.
    run(&mut app, crate::command::Command::Undo);
    let script = app.script();
    assert!(
        script.contains(TYPED) && !script.contains("0.75"),
        "{script}"
    );
    run(&mut app, crate::command::Command::Undo);
    assert_eq!(app.script(), before);
}

/// Each is taken from the script as it is, not as it last compiled.
#[test]
fn a_value_set_while_the_script_does_not_compile_is_kept() {
    let mut app = edited();
    app.type_in_script(&format!("{TYPED}\n"));
    set_value(&mut app, "radius", 0.75);
    let script = app.script();
    assert!(script.contains("radius: f32 = 0.75;"), "{script}");
    assert!(script.contains(TYPED), "{script}");
    assert!(number_field(&app, 0.75).is_some());
}

/// As a person who knows what they want, but not what it is called.
#[test]
fn a_function_is_found_by_what_it_is_for() {
    let mut app = edited();
    app.click(&format!("{} Functions", Icon::Functions.glyph()));
    app.settle();
    assert!(app.shows("sphere") && app.shows("repeat"));
    let search = {
        let drawn = app.drawn();
        let fields = drawn.query_all_by_role(Role::TextInput);
        let place = fields.last().and_then(|field| field.0.bounding_box());
        place.expect("the search is on the screen")
    };
    app.click_in(search);
    app.send(egui::Event::Text("holes row".to_string()));
    app.settle();
    assert!(app.shows("repeat") && !app.shows("sphere"));
    assert!(app.shows("Copy call"), "the only one found is open");
}

/// The pane goes with the script when it moves.
#[test]
fn the_functions_are_beside_a_script_in_its_own_window() {
    #[derive(Resource, Default)]
    struct Written(String);

    fn keep_written(
        mut written: ResMut<Written>,
        outputs: Query<&EguiFullOutput, Without<PrimaryEguiContext>>,
    ) {
        for output in outputs.iter().filter_map(|output| output.as_ref()) {
            written.0.clear();
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape {
                    written.0 += text.galley.text();
                    written.0 += "\n";
                }
            }
        }
    }

    let mut app = TestApp::build(Some(First::Blank { size: 2.0 }), no_gpu());
    app.init_resource::<Written>().add_systems(
        PostUpdate,
        keep_written
            .after(EguiPostUpdateSet::EndPass)
            .before(EguiPostUpdateSet::ProcessOutput),
    );
    let mut app = TestApp::start(app);
    add_step(&mut app);
    app.click(&format!("{} Functions", Icon::Functions.glyph()));
    app.settle();
    app.click(Icon::PopOut.glyph());
    // The panel slides shut.
    app.run_until(|app| !app.shows("sphere"));
    let written = &app.app.world().resource::<Written>().0;
    let lines: Vec<&str> = written.lines().collect();
    assert!(lines.contains(&"sphere"), "{written}");
    assert!(written.contains("fn sdf"), "{written}");
}

/// Where the number field that shows `value` is.
fn number_field(app: &TestApp, value: f64) -> Option<egui::Pos2> {
    let drawn = app.drawn();
    let mut fields = drawn.query_all_by_role(Role::SpinButton);
    let field = fields.find(|field| field.0.numeric_value() == Some(value))?;
    let place = field.0.bounding_box()?;
    Some(egui::pos2(
        ((place.x0 + place.x1) / 2.0) as f32,
        ((place.y0 + place.y1) / 2.0) as f32,
    ))
}

/// However few frames it takes, before what it passed has compiled.
#[test]
fn a_value_dragged_back_is_what_it_was() {
    let mut app = edited();
    let script = "override count: u32 = 3u;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - f32(count); }";
    let set = crate::command::Command::SetScript {
        step: 0,
        script: script.to_string(),
    };
    run(&mut app, set);
    let at = number_field(&app, 3.0).expect("it shows the count");
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: NONE,
    };
    let away = at + egui::vec2(20.0, 0.0);
    app.send(egui::Event::PointerMoved(at));
    app.send(button(at, true));
    for to in [away, at] {
        app.send(egui::Event::PointerMoved(to));
    }
    app.send(button(at, false));
    // The editor shows what the script was a frame ago.
    assert_eq!(app.script(), script.replace("3u", "5u"));
    app.settle();
    assert_eq!(app.script(), script);
}

/// The cow was saved when values were kept beside the script, which says 0.05.
#[test]
fn an_object_saved_before_opens_with_its_values_in_its_scripts() {
    let mut app = TestApp::new(Some(First::File(cow())));
    app.settle();
    let script = app.script();
    assert!(script.contains("amount: f32 = 0.03;"), "{script}");
    app.close_window();
    assert!(app.quit, "it was opened with changes to save");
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

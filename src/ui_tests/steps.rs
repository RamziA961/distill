//! Tests editing the steps and their scripts.

use strum::IntoEnumIterator;

use super::*;
use crate::{files::scripted::answer_next, object::ready_made::READY_MADE};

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
    // Open the file again, because it is packed.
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
    let built_in = distill_protocol::Operation::iter().map(|operation| {
        crate::object::operation::from_client(operation)
            .name()
            .to_string()
    });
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
        // Without a GPU, nothing is measured, but the size of an empty object is that of its
        // box.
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

/// The initial values of a step depend on the size of the model when it was last measured, or on
/// the box while it is empty.
#[test]
fn a_ready_made_step_starts_at_the_models_size() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click(ADD_STEP);
    app.click("Print");
    app.click("Hollow");
    let started = app.script();
    assert!(started.contains("thickness: f32 = 0.04;"), "{started}");
}

/// Nothing below a dialog gets any keys, neither the step window nor the app.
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

    // The step window is on top again, so it gets the keys.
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
        value: Some(value),
        unit: None,
    }];
    let set = distill_protocol::Command::SetValue { values };
    run(app, set);
}

fn run(app: &mut TestApp, command: distill_protocol::Command) {
    crate::command::run(app.app.world_mut(), command).unwrap();
    app.settle();
}

/// Text that was typed but has not been put in yet must not be lost, and must not overwrite the
/// value.
#[test]
fn a_value_set_while_typing_keeps_what_was_typed() {
    let mut app = edited();
    let before = app.script();
    app.type_in_script(&format!("// {TYPED}\n"));
    set_value(&mut app, "radius", 0.75);
    let script = app.script();
    assert!(script.contains("radius: f32 = 0.75;"), "{script}");
    assert!(script.contains(TYPED), "{script}");
    // Do not use the key, which belongs to the text field while the user types in it.
    run(&mut app, distill_protocol::Command::Undo);
    let script = app.script();
    assert!(
        script.contains(TYPED) && !script.contains("0.75"),
        "{script}"
    );
    run(&mut app, distill_protocol::Command::Undo);
    assert_eq!(app.script(), before);
}

/// The values are read from the current script, and not from the version that last compiled.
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

/// This is how someone searches who knows what they want, but not what it is called.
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

/// The pane moves together with the script.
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
    // The panel closes with a sliding animation.
    app.run_until(|app| !app.shows("sphere"));
    let written = &app.app.world().resource::<Written>().0;
    let lines: Vec<&str> = written.lines().collect();
    assert!(lines.contains(&"sphere"), "{written}");
    assert!(written.contains("fn sdf"), "{written}");
}

/// The position of the number field that shows `value`.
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

/// This also works if the drag only takes a few frames, so that the values on the way have not
/// been compiled yet.
#[test]
fn a_value_dragged_back_is_what_it_was() {
    let mut app = edited();
    let script = "override count: u32 = 3u;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - f32(count); }";
    let set = distill_protocol::Command::SetScript {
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
    let mut shown = Vec::new();
    for event in [
        egui::Event::PointerMoved(away),
        egui::Event::PointerMoved(at),
        button(at, false),
    ] {
        app.send(event);
        shown.push(app.script());
    }
    // The editor may show a change in the same frame or in the next one.
    assert!(shown.contains(&script.replace("3u", "5u")), "{shown:?}");
    app.settle();
    assert_eq!(app.script(), script);
}

/// The cow was saved when values were stored separately from the script. The script itself says
/// 0.05.
#[test]
fn an_object_saved_before_opens_with_its_values_in_its_scripts() {
    let mut app = TestApp::new(Some(First::File(cow())));
    app.settle();
    let script = app.script();
    assert!(script.contains("amount: f32 = 0.03;"), "{script}");
    app.close_window();
    assert!(app.quit, "it was opened with changes to save");
}

/// The places of the lists that show `shown`, from the top.
fn lists_of(app: &TestApp, shown: &str) -> Vec<egui::accesskit::Rect> {
    let drawn = app.drawn();
    let lists = drawn.query_all_by_role(Role::ComboBox);
    let lists = lists.filter(|list| list.0.value().as_deref() == Some(shown));
    let mut places: Vec<_> = lists.filter_map(|list| list.0.bounding_box()).collect();
    places.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    places
}

/// Picking another unit converts the value, as a single change to undo.
#[test]
fn a_unit_is_picked_from_a_list() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click(ADD_STEP);
    app.click("Ball");
    app.run_until(|app| !lists_of(app, "unit").is_empty());
    let before = app.script();
    assert!(before.contains("@unit(model)"), "{before}");
    let value = |script: &str| {
        let line = script
            .lines()
            .find(|line| line.starts_with("override radius"));
        let value = line.unwrap().rsplit(' ').next().unwrap();
        value.trim_end_matches(';').parse::<f64>().unwrap()
    };
    // The blend comes before the radius.
    app.click_in(lists_of(&app, "unit")[1]);
    app.click("centimetres");
    app.run_until(|app| !lists_of(app, "cm").is_empty());
    let after = app.script();
    assert!(after.contains("@unit(cm)"), "{after}");
    let (before_value, after_value) = (value(&before), value(&after));
    assert!((before_value / after_value - 10.0).abs() < 1e-4, "{after}");
    run(&mut app, distill_protocol::Command::Undo);
    assert_eq!(app.script(), before);
}

/// If a script gives its choices names, they are picked by name, and this sets the value of the
/// step.
#[test]
fn a_choice_is_picked_from_a_list() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    app.click(ADD_STEP);
    app.click("Cylinder");
    // The choices of the script are known once it has compiled.
    app.run_until(|app| !lists_of(app, "Union").is_empty());
    app.click_in(lists_of(&app, "Union")[0]);
    app.click("Subtraction");
    assert!(lists_of(&app, "Union").is_empty() && !lists_of(&app, "Subtraction").is_empty());
}

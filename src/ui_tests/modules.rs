//! Tests that the window shows an object's modules, and changes their values.

use distill_bevy::{Pipeline, ScriptModules, ScriptSource};
use distill_protocol::Command;

use super::*;
use crate::{
    files::scripted::answer_next,
    object::{Actor, OpenObject},
};

const WHEEL: &str = "// How wide the wheel is.\noverride radius: f32 = 0.75;\n\
    override spokes: f32 = 5.0;\n\
    fn rim(r: f32) -> f32 { return r - radius; }";

/// A step that uses the wheel, but not its spokes.
const STEP: &str = "import object::wheel::rim;\noverride height: f32 = 0.25;\n\
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(rim(length(p.xz)), abs(p.y) - height); }";

/// The wheel with a mistake, so that it does not compile.
fn broken_wheel() -> String {
    WHEEL.replace("r - radius", "r - wrong")
}

/// The app with an object whose only step uses the module `wheel`, but not its spokes. The step is
/// selected.
fn with_wheel() -> TestApp {
    let mut app = edited();
    add_module(&mut app, "wheel", WHEEL);
    let script = STEP.to_string();
    run(&mut app, Command::SetScript { step: 0, script });
    app.click(&step());
    app
}

fn add_module(app: &mut TestApp, name: &str, text: &str) {
    let (name, text) = (Some(name.to_string()), Some(text.to_string()));
    run(app, Command::AddModule { name, text });
}

fn set_module(app: &mut TestApp, name: &str, text: &str) {
    let (name, text) = (name.to_string(), text.to_string());
    run(app, Command::SetModule { name, text });
}

fn listed() -> String {
    format!("{} wheel", Icon::Module.glyph())
}

fn step() -> String {
    format!("{} 1. step 1", Icon::Script.glyph())
}

/// Clicks the wheel, in the list or on the line above the values that the step uses of it.
fn click_wheel(app: &mut TestApp, role: Role) {
    let place = {
        let drawn = app.drawn();
        let mut found = drawn.query_all_by_role(role);
        let wheel = found.find(|node| node.0.label() == Some(listed()));
        wheel.and_then(|wheel| wheel.0.bounding_box())
    };
    app.click_in(place.expect("it is on the screen"));
}

/// The names of the steps and modules that are highlighted because they use the selected module.
fn highlighted(app: &TestApp) -> Vec<String> {
    let drawn = app.drawn();
    let rows = drawn.query_all_by_role(Role::Button);
    let rows = rows.filter(|row| {
        row.0
            .description()
            .is_some_and(|said| said.starts_with("Uses "))
    });
    rows.filter_map(|row| row.0.label()).collect()
}

/// Types `value` in the number field that shows `now`.
fn type_value(app: &mut TestApp, now: f64, value: &str) {
    let at = number_field(app, now).expect("it is shown");
    let at = (f64::from(at.x), f64::from(at.y));
    app.click_in(Rect::new(at.0, at.1, at.0, at.1));
    app.press(egui::Key::A, CTRL);
    app.send(egui::Event::Text(value.to_string()));
    app.press(egui::Key::Enter, egui::Modifiers::NONE);
}

#[test]
fn nothing_is_said_of_modules_without_any() {
    let app = edited();
    assert!(!app.shows("Modules") && !app.shows("Steps"));
}

#[test]
fn a_module_shows_its_values_and_its_text() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    assert_eq!(app.script(), WHEEL);
    assert!(number_field(&app, 0.75).is_some() && number_field(&app, 5.0).is_some());
    assert!(number_field(&app, 0.25).is_none(), "that is the step's");
    app.click(&step());
    assert!(app.script().contains("fn sdf"));
}

/// The value is the module's, so it is written there.
#[test]
fn a_step_shows_and_changes_the_values_it_uses_of_a_module() {
    let mut app = with_wheel();
    let script = app.script();
    assert!(number_field(&app, 0.25).is_some());
    assert!(
        number_field(&app, 5.0).is_none(),
        "the step does not use it"
    );
    type_value(&mut app, 0.75, "0.5");
    assert_eq!(app.script(), script);
    click_wheel(&mut app, Role::Link);
    assert_eq!(app.script(), WHEEL.replace("0.75", "0.5"));
    type_value(&mut app, 5.0, "6");
    let text = WHEEL.replace("0.75", "0.5").replace("5.0;\nfn", "6.0;\nfn");
    assert_eq!(app.script(), text);
    app.press(egui::Key::Z, CTRL);
    assert_eq!(app.script(), WHEEL.replace("0.75", "0.5"));
}

/// The values can still be read from the text, and the step still says that it uses them.
#[test]
fn a_module_that_does_not_compile_is_marked() {
    let mut app = with_wheel();
    // Only the compiler can tell the type of a value like this one.
    let half = "\noverride half = radius * 0.5;";
    set_module(&mut app, "wheel", &format!("{WHEEL}{half}"));
    set_module(&mut app, "wheel", &format!("{}{half}", broken_wheel()));
    assert!(number_field(&app, 0.75).is_some());
    app.click(&format!("{} {}", listed(), Icon::Failed.glyph()));
    assert_eq!(highlighted(&app), [step()]);
    assert!(number_field(&app, 0.75).is_some() && app.shows("half"));
    let drawn = app.drawn();
    let mut labels = drawn.query_all_by_role(Role::Label);
    assert!(
        labels.any(|label| label.0.value().is_some_and(|text| text.contains("wrong"))),
        "it says what is wrong"
    );
}

#[test]
fn what_uses_the_selected_module_is_highlighted() {
    let mut app = with_wheel();
    let cart = "import object::wheel::rim;\nfn cart() -> f32 { return rim(1.0); }";
    add_module(&mut app, "cart", cart);
    add_step(&mut app);
    assert!(highlighted(&app).is_empty(), "no module is selected");
    click_wheel(&mut app, Role::Button);
    let cart = format!("{} cart", Icon::Module.glyph());
    assert_eq!(
        highlighted(&app),
        [cart.clone(), step()],
        "not the new step"
    );
    app.click(&cart);
    assert!(highlighted(&app).is_empty(), "nothing uses the cart");
}

#[test]
fn a_step_is_shown_once_the_module_is_gone_or_a_step_is_added() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    let name = "wheel".to_string();
    run(&mut app, Command::RemoveModule { name });
    assert!(app.script().contains("fn sdf"));
    run(&mut app, Command::Undo);
    assert_eq!(app.script(), WHEEL);
    add_step(&mut app);
    assert!(app.script().contains("fn sdf"));
    assert!(!app.script().contains("wheel"), "it is the new step");
}

/// The text of the module `name` in the object, whatever the window shows.
fn module_text(app: &TestApp, name: &str) -> Option<String> {
    let world = app.app.world();
    let all = world.resource::<OpenObject>().modules();
    let all = world.resource::<Assets<ScriptModules>>().get(all).unwrap();
    all.0.get(name).cloned()
}

#[test]
fn a_module_is_added_from_the_same_window_as_a_step() {
    let mut app = edited();
    for name in ["module_1", "module_2"] {
        app.click(ADD);
        app.click(MODULE);
        assert!(!app.shows(MODULE), "the window is closed");
        assert_eq!(module_text(&app, name), Some(app.script()), "it is shown");
    }
    let script = "import object::module_2::size;\n\
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return length(p) - size; }";
    let script = script.to_string();
    run(&mut app, Command::SetScript { step: 0, script });
    assert_eq!(
        app.drawn().query_all_by_label(&step()).count(),
        1,
        "it compiles"
    );
    app.press(egui::Key::Z, CTRL);
    app.press(egui::Key::Z, CTRL);
    assert_eq!(
        module_text(&app, "module_2"),
        None,
        "adding it can be undone"
    );
    assert!(module_text(&app, "module_1").is_some());
}

/// Adds a module with the button.
fn click_add_module(app: &mut TestApp) {
    app.click(ADD);
    app.click(MODULE);
}

/// Otherwise a step that still imports from a removed module would use the new one.
#[test]
fn a_new_module_never_gets_a_name_that_is_still_imported() {
    let mut app = edited();
    let script = "import object::module_1::size;".to_string();
    run(&mut app, Command::SetScript { step: 0, script });
    click_add_module(&mut app);
    assert!(module_text(&app, "module_1").is_none() && module_text(&app, "module_2").is_some());
}

#[test]
fn undoing_in_a_module_never_brings_back_the_text_of_a_removed_one() {
    let mut app = edited();
    click_add_module(&mut app);
    app.type_in_script("// old\n");
    // The field only keeps a text to go back to once nothing is typed for a second.
    let until = Instant::now() + Duration::from_millis(1200);
    app.run_until(|_| Instant::now() > until);
    app.click(Icon::Remove.glyph());
    click_add_module(&mut app);
    assert!(
        module_text(&app, "module_1").is_some(),
        "the name is free again"
    );
    let blank = app.script();
    app.type_in_script("// new\n");
    for _ in 0..3 {
        app.press(egui::Key::Z, CTRL);
        assert!(!app.script().contains("old"));
    }
    assert_eq!(app.script(), blank, "what was typed in this one is undone");
}

#[test]
fn a_removed_module_comes_back_with_what_was_typed_last() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    app.type_in_script("// typed\n");
    let typed = app.script();
    assert!(typed.contains("// typed"));
    run(
        &mut app,
        Command::RemoveModule {
            name: "wheel".to_string(),
        },
    );
    assert!(!app.shows("Modules"));
    app.press(egui::Key::Z, CTRL);
    assert_eq!(module_text(&app, "wheel"), Some(typed));
}

/// What the user typed before is a change of its own, and does not come back later.
#[test]
fn a_module_that_an_agent_sets_while_it_is_typed_in_keeps_the_agents_text() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    app.type_in_script("// typed\n");
    let typed = app.script();
    let set = WHEEL.replace("0.75", "0.5");
    let (name, text) = ("wheel".to_string(), set.clone());
    let command = Command::SetModule { name, text };
    crate::command::run_by(app.app.world_mut(), command, Actor::Agent).unwrap();
    let until = Instant::now() + Duration::from_millis(400);
    app.run_until(|_| Instant::now() > until);
    assert_eq!(module_text(&app, "wheel").as_ref(), Some(&set));
    assert_eq!(app.script(), set);
    run(&mut app, Command::Undo);
    assert_eq!(app.script(), typed);
}

#[test]
fn a_module_is_removed_with_its_button() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    app.click(Icon::Remove.glyph());
    assert_eq!(module_text(&app, "wheel"), None);
    assert!(app.script().contains("fn sdf"), "the step is shown");
}

/// What is typed in a module is used once the user pauses, and is never lost before that.
#[test]
fn typing_in_a_module_changes_it() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    app.type_in_script("// typed\n");
    let typed = app.script();
    assert_ne!(typed, WHEEL);
    app.click(&step());
    assert!(app.script().contains("fn sdf"));
    assert_eq!(module_text(&app, "wheel"), Some(typed.clone()));
    click_wheel(&mut app, Role::Button);
    app.type_in_script("// more\n");
    let more = app.script();
    app.run_until(|app| module_text(app, "wheel").as_ref() == Some(&more));
    app.press(egui::Key::Z, CTRL);
    // Undo works while the text has the keys.
    assert!(app.script().contains("rim") && !app.script().contains("more"));
}

#[test]
fn saving_straight_after_typing_in_a_module_saves_it() {
    let dir = folder("typed module");
    let file = dir.join("typed.distill");
    let mut app = with_wheel();
    answer_next(Some(file.clone()));
    click_wheel(&mut app, Role::Button);
    app.type_in_script("// typed\n");
    let typed = app.script();
    app.press(egui::Key::S, CTRL);
    let app = TestApp::new(Some(First::File(file)));
    assert_eq!(module_text(&app, "wheel"), Some(typed));
    std::fs::remove_dir_all(dir).unwrap();
}

/// The place of the field with the name of the selected module, which is `name`.
fn name_field(app: &TestApp, name: &str) -> Rect {
    let drawn = app.drawn();
    let mut fields = drawn.query_all_by_role(Role::TextInput);
    let field = fields.find(|field| field.0.value().as_deref() == Some(name));
    let place = field.and_then(|field| field.0.bounding_box());
    place.expect("it is on the screen")
}

/// Types `to` in the field with the name of the module `wheel`, which is selected, without leaving
/// the field.
fn type_name(app: &mut TestApp, to: &str) {
    let field = name_field(app, "wheel");
    app.click_in(field);
    app.press(egui::Key::A, CTRL);
    app.send(egui::Event::Text(to.to_string()));
}

/// The names of the object's modules, and the script of its step.
fn names_and_script(app: &TestApp) -> (Vec<String>, String) {
    let world = app.app.world();
    let object = world.resource::<OpenObject>();
    let modules = world.resource::<Assets<ScriptModules>>();
    let modules = modules.get(object.modules()).unwrap();
    let pipeline = object.pipeline(world.resource::<Assets<Pipeline>>());
    let script = pipeline.unwrap().steps[0].script().unwrap();
    let script = world.resource::<Assets<ScriptSource>>().get(script);
    (
        modules.0.keys().cloned().collect(),
        script.unwrap().text.clone(),
    )
}

#[test]
fn a_module_is_renamed_with_everything_that_imports_it() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    let before = names_and_script(&app);
    type_name(&mut app, "gear");
    assert_eq!(names_and_script(&app), before, "half a name is not used");
    app.press(egui::Key::Enter, egui::Modifiers::NONE);

    let after = (vec!["gear".to_string()], STEP.replace("wheel", "gear"));
    assert_eq!(names_and_script(&app), after);
    assert_eq!(app.script(), WHEEL, "the same module is shown");
    name_field(&app, "gear");

    // It is one change, and the module stays selected when it is undone.
    run(&mut app, Command::Undo);
    assert_eq!(names_and_script(&app), before);
    name_field(&app, "wheel");
    run(&mut app, Command::Redo);
    assert_eq!(names_and_script(&app), after);
    name_field(&app, "gear");
}

#[test]
fn a_module_is_renamed_when_its_field_is_left() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    type_name(&mut app, "gear");
    app.click(&step());
    let after = (vec!["gear".to_string()], STEP.replace("wheel", "gear"));
    assert_eq!(names_and_script(&app), after);
    assert_eq!(app.script(), after.1, "the step that was clicked is shown");
}

#[test]
fn escape_keeps_a_modules_name() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    let before = names_and_script(&app);
    type_name(&mut app, "gear");
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert_eq!(names_and_script(&app), before);
    name_field(&app, "wheel");
}

#[test]
fn what_is_typed_in_a_module_is_kept_when_it_is_renamed() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    app.type_in_script("// typed\n");
    let typed = app.script();
    let (name, to) = ("wheel".to_string(), "gear".to_string());
    run(&mut app, Command::RenameModule { name, to });
    assert_eq!(module_text(&app, "gear"), Some(typed.clone()));
    assert_eq!(app.script(), typed);
}

#[test]
fn a_module_that_cannot_be_renamed_changes_nothing() {
    let mut app = with_wheel();
    add_module(&mut app, "hub", "override size: f32 = 1.0;");
    let mut refused = |name: &str, to: &str| {
        let before = names_and_script(&app);
        let (name, to) = (name.to_string(), to.to_string());
        let rename = Command::RenameModule { name, to };
        let error = crate::command::run(app.app.world_mut(), rename).unwrap_err();
        assert_eq!(names_and_script(&app), before);
        error.to_string()
    };
    assert!(refused("rim", "gear").contains("no module `rim`"));
    assert!(refused("wheel", "hub").contains("already a module `hub`"));
    assert!(refused("wheel", "Two words").contains("lowercase"));

    let script = format!("{STEP} oops(");
    run(&mut app, Command::SetScript { step: 0, script });
    let (name, to) = ("wheel".to_string(), "gear".to_string());
    let error = crate::command::run(app.app.world_mut(), Command::RenameModule { name, to });
    let error = error.unwrap_err().to_string();
    assert!(
        error.contains("step `step 1` mentions it and has a syntax error"),
        "{error}"
    );
    assert_eq!(names_and_script(&app).0, ["hub", "wheel"]);
}

/// The click that leaves the field does what it would do otherwise.
#[test]
fn a_value_changes_with_the_click_that_renames_its_module() {
    let mut app = with_wheel();
    set_module(
        &mut app,
        "wheel",
        &format!("{WHEEL}\noverride flat: bool = false;"),
    );
    click_wheel(&mut app, Role::Button);
    type_name(&mut app, "gear");
    let place = {
        let drawn = app.drawn();
        let boxes = drawn.query_all_by_role(Role::CheckBox);
        // The other ones are above, and switch the steps on.
        let places = boxes.filter_map(|found| found.0.bounding_box());
        places.max_by(|a, b| a.y0.total_cmp(&b.y0)).unwrap()
    };
    app.click_in(place);
    let gear = module_text(&app, "gear").expect("it is renamed");
    assert!(gear.contains("flat: bool = true"), "{gear}");
}

#[test]
fn a_module_is_removed_while_its_name_is_typed() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    type_name(&mut app, "gear");
    app.click(Icon::Remove.glyph());
    assert!(names_and_script(&app).0.is_empty());
    let failed = app
        .app
        .world()
        .resource::<Messages<crate::command::CommandFailed>>();
    assert!(failed.is_empty(), "nothing else is asked for");
}

#[test]
fn half_a_name_is_dropped_when_something_else_is_shown() {
    let mut app = with_wheel();
    click_wheel(&mut app, Role::Button);
    type_name(&mut app, "gea");
    // An agent adds a module, which is then shown.
    add_module(&mut app, "hub", "override size: f32 = 1.0;");
    click_wheel(&mut app, Role::Button);
    name_field(&app, "wheel");
}

#[test]
fn adding_and_setting_a_module_are_not_mixed_up() {
    let mut app = with_wheel();
    let other = "override size: f32 = 1.0;".to_string();
    let mut refused = |command| {
        let error = crate::command::run(app.app.world_mut(), command).unwrap_err();
        assert_eq!(names_and_script(&app).0, ["wheel"]);
        assert_eq!(module_text(&app, "wheel").as_deref(), Some(WHEEL));
        error.to_string()
    };
    let (name, text) = ("weel".to_string(), other.clone());
    assert!(refused(Command::SetModule { name, text }).contains("there are wheel"));
    for (name, why) in [("wheel", "already a module"), ("two words", "lowercase")] {
        let (name, text) = (Some(name.to_string()), Some(other.clone()));
        assert!(refused(Command::AddModule { name, text }).contains(why));
    }
}

//! Tests that the window shows an object's modules, and changes their values.

use distill_protocol::Command;

use super::*;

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

/// The app with an object whose only step uses the module `wheel`, but not its spokes.
fn with_wheel() -> TestApp {
    let mut app = edited();
    set_module(&mut app, "wheel", WHEEL);
    let script = STEP.to_string();
    run(&mut app, Command::SetScript { step: 0, script });
    app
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
    app.type_in_script("typed");
    assert_eq!(app.script(), WHEEL, "it is only to read");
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
    set_module(&mut app, "cart", cart);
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

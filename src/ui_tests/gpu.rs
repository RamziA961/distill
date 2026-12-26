//! What needs the steps to run, and so a GPU.

use super::*;
use distill_bevy::PipelineStatus;
use distill_protocol::MeasureParams;

use crate::{
    command::{self, Command},
    files::scripted::{answer_next, suggested},
};

const SAVED: &str = "Saved ball.stl";

/// Runs the app until it shows `label`.
fn wait_for(app: &mut TestApp, label: &str) {
    app.run_until(|app| app.shows(label));
}

#[test]
fn exports_are_written_and_their_note_goes_once_the_panel_opens_again() {
    let dir = folder("export");
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    app.click("Export…");
    answer_next(Some(dir.join("ball.stl")));
    app.click("Export STL…");
    wait_for(&mut app, SAVED);
    // A header, and 50 bytes for each triangle.
    let written = std::fs::metadata(dir.join("ball.stl")).unwrap().len();
    assert!(written > 84 + 50 * 1000, "{written} bytes");

    app.click("Export…");
    assert!(!app.shows(SAVED));
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.shows(SAVED));

    app.click("Export…");
    app.click("PNG slices");
    answer_next(Some(dir.join("ball.zip")));
    app.click("Export slices…");
    assert!(suggested().is_some_and(|name| name.ends_with("_occ.zip")));
    wait_for(&mut app, "Saved ball.zip");
    let slices = std::fs::File::open(dir.join("ball.zip")).unwrap();
    assert!(zip::ZipArchive::new(slices).unwrap().len() > 50);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Adds the ready-made step titled `title` from the window, once the model is measured.
fn add_ready_made(app: &mut TestApp, title: &str) {
    app.click(ADD_STEP);
    app.click(title);
    app.run_until(|app| !app.shows(BLANK));
    app.settle();
}

/// The model's volume, once every step has run.
fn volume(app: &mut TestApp) -> f32 {
    // A change takes a frame to be seen.
    app.settle();
    app.run_until(|app| {
        let world = app.app.world_mut();
        let mut statuses = world.query::<&PipelineStatus>();
        statuses.iter(world).all(PipelineStatus::is_settled)
    });
    let params = MeasureParams {
        volume: true,
        ..default()
    };
    let world = app.app.world_mut();
    let measured = world.run_system_cached_with(crate::measure::measure, params);
    measured.unwrap().unwrap().volume.unwrap()
}

/// Each ready-made step on a ball, with the values it starts with, against the volume worked
/// out by hand.
#[test]
fn ready_made_steps_do_what_they_say_to_a_ball() {
    use std::f32::consts::PI;

    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    let ball = 4.0 / 3.0 * PI * 0.5_f32.powi(3);
    let near = |volume: f32, expected: f32| (volume - expected).abs() < 0.003 * ball;
    let start = volume(&mut app);
    assert!(near(start, ball), "{start} is not {ball}");

    // A wall of 2% of its size, 0.02; and 2% of its height off the bottom.
    let shell = ball - 4.0 / 3.0 * PI * 0.48_f32.powi(3);
    let cap = PI * 0.02_f32.powi(2) * (1.5 - 0.02) / 3.0;
    let mut add = |title: &str| {
        add_ready_made(&mut app, title);
        volume(&mut app)
    };
    let hollowed = add("Hollow");
    assert!(near(hollowed, shell), "{hollowed} is not {shell}");
    // A hole of 3% of its size through that wall, and nothing more.
    let drilled = hollowed - add("Drain hole");
    let hole = PI * 0.03_f32.powi(2) * 0.02;
    assert!(
        (drilled - hole).abs() < 0.2 * hole,
        "{drilled} is not {hole}"
    );

    for (title, expected) in [
        ("Flat base", ball - cap),
        ("Cut", ball / 2.0),
        ("Twist", ball),
    ] {
        let first = Some(First::Blank { size: 2.0 });
        let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
        add_step(&mut app);
        add_ready_made(&mut app, title);
        let volume = volume(&mut app);
        assert!(
            near(volume, expected),
            "{title}: {volume} is not {expected}"
        );
    }
}

/// A ready-made step's values start from the result as it stands, whichever step is previewed
/// and however soon after a change it is added.
#[test]
fn a_ready_made_step_starts_from_the_result_as_it_stands() {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    volume(&mut app);
    let run = |app: &mut TestApp, command| command::run(app.app.world_mut(), command);
    let add = |script: Option<&str>, ready_made: Option<&str>| Command::AddStep {
        name: None,
        script: script.map(str::to_string),
        built_in: None,
        ready_made: ready_made.map(str::to_string),
    };

    // A ball 4 across in place of one 1 across, which is still what is previewed.
    let larger = "import distill::sdf::sphere;
        fn sdf(p: vec3<f32>, d: f32) -> f32 { return sphere(p, 2.0); }";
    run(&mut app, add(Some(larger), None)).unwrap();
    run(&mut app, Command::Preview { step: Some(0) }).unwrap();
    // Even at once, it is not taken for the size it was.
    let hollow = add(None, Some("hollow"));
    assert!(run(&mut app, hollow.clone()).unwrap_err().is_not_ready());
    app.run_until(|app| run(app, hollow.clone()).is_ok());
    app.settle();
    assert!(
        app.script().contains("thickness: f32 = 0.08;"),
        "{}",
        app.script()
    );

    // Nor is the size before an undo or a new value.
    volume(&mut app);
    run(&mut app, Command::Undo).unwrap();
    run(&mut app, Command::Undo).unwrap();
    assert!(run(&mut app, hollow.clone()).unwrap_err().is_not_ready());
    app.run_until(|app| run(app, hollow.clone()).is_ok());
    app.settle();
    assert!(
        app.script().contains("thickness: f32 = 0.02;"),
        "{}",
        app.script()
    );
}

/// Each shape on its own, at the size it starts with in a box 2 across, against its volume
/// worked out by hand.
#[test]
fn shapes_start_at_the_volumes_their_values_say() {
    use std::f32::consts::PI;

    let ball = |r: f32| 4.0 / 3.0 * PI * r.powi(3);
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    for (title, expected) in [
        ("Ball", ball(0.4)),
        ("Box", 0.6 * 0.6 * 0.6),
        ("Cylinder", PI * 0.3 * 0.3 * 0.8),
        ("Cone", PI * 0.4 * 0.4 * 0.8 / 3.0),
        ("Capsule", PI * 0.2 * 0.2 * 0.6 + ball(0.2)),
        ("Torus", 2.0 * PI * PI * 0.4 * 0.1 * 0.1),
        ("Tube", PI * (0.4 * 0.4 - 0.3 * 0.3) * 0.6),
        ("Prism", 3.0 * 0.4 * 0.4 * (PI / 3.0).sin() * 0.6),
        ("Wedge", 0.6 * 0.4 * 0.8 / 2.0),
    ] {
        add_ready_made(&mut app, title);
        let volume = volume(&mut app);
        let off = (volume - expected).abs() / expected;
        assert!(off < 0.01, "{title}: {volume} is not {expected}");
        app.press(egui::Key::Z, CTRL);
    }
}

/// The volumes of its union, subtraction and intersection add up, whatever it is put together with.
#[test]
fn a_shape_is_a_union_subtraction_or_intersection() {
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    let ball = volume(&mut app);
    // On top of the ball, 0.3 across.
    add_ready_made(&mut app, "Box");
    let mut with = |operation: f64| {
        let set = Command::SetValue {
            step: 1,
            name: "operation".to_string(),
            value: Some(operation),
        };
        command::run(app.app.world_mut(), set).unwrap();
        volume(&mut app)
    };
    let (union, subtraction, intersection) = (with(0.0), with(1.0), with(2.0));
    let shape = 0.3_f32.powi(3);
    let near = |a: f32, b: f32| (a - b).abs() < 0.01 * shape;
    assert!(
        intersection > 0.2 * shape && intersection < 0.8 * shape,
        "{intersection}"
    );
    assert!(near(union, ball + shape - intersection), "{union}");
    assert!(near(subtraction, ball - intersection), "{subtraction}");
}

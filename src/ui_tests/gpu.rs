//! What needs the steps to run, and so a GPU.

use std::time::{Duration, Instant};

use super::*;
use crate::{
    editor::ModelTotals,
    files::scripted::{answer_next, suggested},
};

const SAVED: &str = "Saved ball.stl";

/// Runs the app until it shows `label`.
fn wait_for(app: &mut TestApp, label: &str) {
    let started = Instant::now();
    while !app.shows(label) {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{:#?}",
            app.drawn()
        );
        app.frame();
    }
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

/// The model's volume, once every step has run and it has been measured.
fn volume(app: &mut TestApp) -> f32 {
    let started = Instant::now();
    // The change itself takes a few frames to be seen.
    app.settle();
    loop {
        let totals = app.app.world().resource::<ModelTotals>();
        if let (true, Some(totals)) = (totals.current, totals.totals) {
            return totals.volume;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "not measured");
        app.frame();
    }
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
        app.click(ADD_STEP);
        app.click(title);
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
        volume(&mut app);
        app.click(ADD_STEP);
        app.click(title);
        let volume = volume(&mut app);
        assert!(
            near(volume, expected),
            "{title}: {volume} is not {expected}"
        );
    }
}

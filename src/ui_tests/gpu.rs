//! What needs the steps to run, and so a GPU.

use std::time::{Duration, Instant};

use super::*;
use crate::files::scripted::{answer_next, suggested};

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

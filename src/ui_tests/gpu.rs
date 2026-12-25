//! What needs the steps to run, and so a GPU.

use std::time::{Duration, Instant};

use super::*;
use crate::files::scripted::answer_next;

const SAVED: &str = "Saved ball.stl";

#[test]
fn an_export_is_written_and_its_note_goes_once_the_panel_opens_again() {
    let dir = folder("export");
    let first = Some(First::Blank { size: 2.0 });
    let mut app = TestApp::rendering(first, crate::gpu::render_plugin());
    add_step(&mut app);
    app.click("Export…");
    answer_next(Some(dir.join("ball.stl")));
    app.click("Export STL…");
    let started = Instant::now();
    while !app.shows(SAVED) {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{:#?}",
            app.drawn()
        );
        app.frame();
    }
    // A header, and 50 bytes for each triangle.
    let written = std::fs::metadata(dir.join("ball.stl")).unwrap().len();
    assert!(written > 84 + 50 * 1000, "{written} bytes");

    app.click("Export…");
    assert!(!app.shows(SAVED));
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.shows(SAVED));
    std::fs::remove_dir_all(dir).unwrap();
}

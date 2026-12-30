//! Tests the notices over the 3D view.

use super::*;
use crate::ui::notice::{Kind, Notice, Notices};

const TEXT: &str = "Saved ball.stl";
const CAPTION: &str = "It is round";

/// Shows a notice for the given number of `seconds`.
fn show(app: &mut TestApp, seconds: f32) {
    app.app.world_mut().resource_mut::<Notices>().show(Notice {
        about: "test",
        kind: Kind::Done,
        text: TEXT.to_string(),
        caption: CAPTION.to_string(),
        more: String::new(),
        seconds,
    });
    app.settle();
}

#[test]
fn a_notice_goes_after_its_time_or_a_click() {
    let mut app = TestApp::new(Some(First::Blank { size: 2.0 }));
    show(&mut app, 1.0);
    assert!(app.shows(TEXT));
    app.run_until(|app| !app.shows(TEXT));

    show(&mut app, 3600.0);
    // Another notice about the same subject replaces this one. Otherwise, there would be two.
    show(&mut app, 3600.0);
    app.click(TEXT);
    assert!(!app.shows(TEXT));

    show(&mut app, 3600.0);
    app.click(CAPTION);
    assert!(!app.shows(TEXT));
}

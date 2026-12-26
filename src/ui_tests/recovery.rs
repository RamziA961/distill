//! Changes not saved, after the app ends without closing.

use std::time::{Duration, Instant};

use super::*;
use crate::{
    files::scripted::answer_next,
    recovery::{Place, RecoveryPlugin},
};

const TYPED: &str = "typed_by_the_test";

/// The app on `first`, keeping its copies in `folder`.
fn recovering(folder: &Path, first: Option<First>) -> TestApp {
    recovering_every(Duration::ZERO, folder, first)
}

/// The same, looking for changes this often.
fn recovering_every(every: Duration, folder: &Path, first: Option<First>) -> TestApp {
    let mut app = TestApp::build(first, no_gpu());
    app.add_plugins(RecoveryPlugin {
        place: Place::in_folder(folder.to_path_buf()),
        every,
        offers: true,
    });
    let mut app = TestApp::start(app);
    rest(&mut app);
    app
}

/// Runs the app until any copy is found, written or removed: off its frames, so for a while.
fn rest(app: &mut TestApp) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(100) {
        app.frame();
    }
    app.settle();
}

/// How many copies are in `folder`.
fn copies(folder: &Path) -> usize {
    std::fs::read_dir(folder).map_or(0, Iterator::count)
}

/// Dropped, an app stops as one that crashed does: without being asked to quit.
#[test]
fn changes_are_restored_after_a_crash_and_are_still_not_saved() {
    let dir = folder("crash");
    let mut app = recovering(&dir, Some(First::File(cow())));
    assert_eq!(copies(&dir), 0, "nothing to lose");
    app.type_in_script(TYPED);
    rest(&mut app);
    drop(app);

    let mut app = recovering(&dir, None);
    assert!(app.shows("Restore unsaved changes to cow.distill?"));
    app.click("Restore");
    rest(&mut app);
    assert!(app.script().contains(TYPED));
    assert_eq!(app.title(), "cow.distill * — distill");
    // Still kept, should it crash again.
    assert_eq!(copies(&dir), 1);
    drop(app);
    let mut app = recovering(&dir, None);
    app.click("Restore");
    assert!(app.script().contains(TYPED));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_copy_goes_once_its_object_is_saved() {
    let dir = folder("copy-saved");
    let copies_in = dir.join("copies");
    let mut app = recovering(&copies_in, Some(First::Blank { size: 2.0 }));
    add_step(&mut app);
    rest(&mut app);
    assert_eq!(copies(&copies_in), 1);
    answer_next(Some(dir.join("mine.distill")));
    app.press(egui::Key::S, CTRL);
    rest(&mut app);
    assert_eq!(copies(&copies_in), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_copy_goes_when_its_changes_are_discarded() {
    let dir = folder("copy-discarded");
    let mut app = recovering(&dir, Some(First::Blank { size: 2.0 }));
    add_step(&mut app);
    rest(&mut app);
    assert_eq!(copies(&dir), 1);
    app.close_window();
    app.click("Discard");
    assert!(app.quit);
    assert_eq!(copies(&dir), 0);

    // Or when it is not wanted back.
    let mut app = recovering(&dir, Some(First::Blank { size: 2.0 }));
    add_step(&mut app);
    rest(&mut app);
    drop(app);
    let mut app = recovering(&dir, None);
    app.click("Discard");
    rest(&mut app);
    assert_eq!(copies(&dir), 0);
    assert!(!app.shows("Restore"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_app_still_running_is_not_offered_as_lost() {
    let dir = folder("copy-running");
    let mut first = recovering(&dir, Some(First::Blank { size: 2.0 }));
    add_step(&mut first);
    rest(&mut first);
    let second = recovering(&dir, None);
    assert!(!second.shows("Restore"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_copy_that_cannot_be_read_is_told_of_until_discarded() {
    let dir = folder("copy-unreadable");
    let mut app = recovering(&dir, Some(First::Blank { size: 2.0 }));
    add_step(&mut app);
    rest(&mut app);
    drop(app);
    let copy = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
    std::fs::write(copy.path().join("draft.json"), "{").unwrap();
    for (answer, left) in [("Keep", 1), ("Discard", 0)] {
        let mut app = recovering(&dir, None);
        assert!(app.shows("Could not restore unsaved changes"));
        app.click(answer);
        rest(&mut app);
        assert!(!app.shows("Could not restore unsaved changes"));
        assert_eq!(copies(&dir), left);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Or a page closed just after saving would offer back what was saved.
#[test]
fn a_copy_goes_at_once_and_not_at_the_next_look() {
    let dir = folder("copy-at-once");
    let copies_in = dir.join("copies");
    let every = Duration::from_secs(2);
    let mut app = recovering_every(every, &copies_in, Some(First::Blank { size: 2.0 }));
    add_step(&mut app);
    let start = Instant::now();
    while copies(&copies_in) == 0 {
        assert!(start.elapsed() < every * 5, "there is never a copy");
        app.frame();
    }
    rest(&mut app);
    answer_next(Some(dir.join("mine.distill")));
    let saved = Instant::now();
    app.press(egui::Key::S, CTRL);
    rest(&mut app);
    assert_eq!(copies(&copies_in), 0);
    assert!(saved.elapsed() < every, "too slow to tell");
    std::fs::remove_dir_all(dir).unwrap();
}

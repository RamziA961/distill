//! Changes not saved, after the app ends without closing.

use super::*;
use crate::{
    files::scripted::{answer_later, answer_next},
    recovery::{Place, RecoveryPlugin, is_at_rest, look_every},
};

const TYPED: &str = "typed_by_the_test";

/// The app on `first`, keeping its copies in `folder`.
fn recovering(folder: &Path, first: Option<First>) -> TestApp {
    let mut app = TestApp::build(first, no_gpu());
    app.add_plugins(RecoveryPlugin {
        place: Place::in_folder(folder.to_path_buf()),
        every: Duration::ZERO,
        offers: true,
    });
    let mut app = TestApp::start(app);
    rest(&mut app);
    app
}

/// Runs the app until any copy is found, written or removed, which is done off its frames.
fn rest(app: &mut TestApp) {
    app.settle();
    rest_once(app, |_| true);
}

/// Runs the app until `done`, which a save may take a while to be, and then as [`rest`] does.
fn rest_once(app: &mut TestApp, done: impl Fn(&TestApp) -> bool) {
    app.run_until(|app| is_at_rest(app.app.world_mut()) && done(app));
    app.settle();
}

/// How many copies are in `folder`.
fn copies(folder: &Path) -> usize {
    std::fs::read_dir(folder).map_or(0, Iterator::count)
}

const NOTICE: &str = "Unsaved changes to cow.distill are under Restore";

/// Whether there is anything in the Restore menu, which is there all the same.
fn can_restore(app: &TestApp) -> bool {
    !app.drawn().get_by_label("Restore").0.is_disabled()
}

/// Opens the Restore menu, and clicks what in it has `label` in its name.
fn click_in_menu(app: &mut TestApp, label: &str) {
    app.click("Restore");
    let place = {
        let drawn = app.drawn();
        // The menu's are drawn last.
        let item = drawn.query_all_by_label_contains(label).last();
        item.and_then(|node| node.0.bounding_box())
    };
    app.click_in(place.unwrap_or_else(|| panic!("{label} is not in the menu")));
}

/// Leaves a copy in `folder` of the cow, changed.
fn crash(folder: &Path) {
    let mut app = recovering(folder, Some(First::File(cow())));
    app.type_in_script(TYPED);
    rest(&mut app);
}

/// Dropped, an app stops as one that crashed does: without being asked to quit.
#[test]
fn changes_are_restored_after_a_crash_and_are_still_not_saved() {
    let dir = folder("crash");
    let mut app = recovering(&dir, Some(First::File(cow())));
    assert_eq!(copies(&dir), 0, "nothing to lose");
    drop(app);
    crash(&dir);

    app = recovering(&dir, None);
    assert!(app.shows(NOTICE));
    click_in_menu(&mut app, "cow.distill, moments ago");
    rest(&mut app);
    assert!(app.script().contains(TYPED));
    assert_eq!(app.title(), "cow.distill * — distill");
    assert!(!can_restore(&app), "there is nothing more to restore");
    // Still kept, should it crash again, and told of again.
    assert_eq!(copies(&dir), 1);
    drop(app);
    let app = recovering(&dir, None);
    assert!(app.shows(NOTICE));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Passed over, a copy is told of no more, but is in the menu from then on.
#[test]
fn a_copy_is_told_of_once_and_stays_in_the_menu() {
    let dir = folder("copy-told");
    crash(&dir);
    let mut app = recovering(&dir, None);
    app.click(NOTICE);
    assert!(!app.shows(NOTICE), "a click takes it away");
    drop(app);

    let mut app = recovering(&dir, None);
    assert!(!app.shows(NOTICE));
    click_in_menu(&mut app, "cow.distill, moments ago");
    rest(&mut app);
    assert!(app.script().contains(TYPED));
    assert_eq!(copies(&dir), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn restoring_asks_about_the_open_objects_changes_first() {
    let dir = folder("copy-over");
    crash(&dir);
    let mut app = recovering(&dir, Some(First::Blank { size: 2.0 }));
    add_step(&mut app);
    rest(&mut app);
    assert_eq!(copies(&dir), 2);
    let ask = |app: &mut TestApp| {
        click_in_menu(app, "cow.distill, ");
        app.run_until(|app| app.shows("Discard changes to untitled?"));
        app.settle();
    };
    ask(&mut app);
    app.click("Cancel");
    rest(&mut app);
    assert!(app.title().starts_with("untitled"));
    assert_eq!(copies(&dir), 2);

    ask(&mut app);
    app.click("Discard");
    rest(&mut app);
    assert!(app.script().contains(TYPED));
    assert_eq!(copies(&dir), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Or the next save would write the older changes over them.
#[test]
fn what_was_saved_before_restoring_is_not_written_over() {
    const NEWER: &str = "typed_since";
    let dir = folder("copy-older");
    let (copies_in, file) = (dir.join("copies"), dir.join("cow.distill"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(cow(), &file).unwrap();
    let open = || recovering(&copies_in, Some(First::File(file.clone())));
    let mut app = open();
    app.type_in_script(TYPED);
    rest(&mut app);
    drop(app);

    let mut app = open();
    app.type_in_script(NEWER);
    rest(&mut app);
    click_in_menu(&mut app, "cow.distill, ");
    app.run_until(|app| app.shows("Save changes to cow.distill?"));
    app.settle();
    app.click("Save");
    rest(&mut app);
    assert!(app.script().contains(TYPED));

    let saved = std::fs::read(&file).unwrap();
    answer_next(Some(dir.join("restored.distill")));
    app.press(egui::Key::S, CTRL);
    rest_once(&mut app, |_| copies(&copies_in) == 0);
    assert!(
        std::fs::read(&file).unwrap() == saved,
        "it was written over"
    );
    assert!(dir.join("restored.distill").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// An export under way needs the object it is of, and a dialog to open another comes first.
#[test]
fn nothing_is_restored_while_a_file_dialog_is_open() {
    let dir = folder("copy-dialog");
    crash(&dir);
    for exporting in [true, false] {
        let mut app = recovering(&dir, Some(First::Blank { size: 2.0 }));
        assert!(can_restore(&app));
        let answer = answer_later(dir.join("ball.stl"));
        if exporting {
            app.click("Export");
            app.click("Export STL…");
        } else {
            app.press(egui::Key::O, CTRL);
        }
        app.settle();
        assert!(!can_restore(&app), "exporting: {exporting}");
        drop(app);
        drop(answer);
    }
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
    rest_once(&mut app, |_| copies(&copies_in) == 0);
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
    click_in_menu(&mut app, Icon::Remove.glyph());
    rest(&mut app);
    assert_eq!(copies(&dir), 0);
    app.press(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!can_restore(&app));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_app_still_running_is_not_offered_as_lost() {
    let dir = folder("copy-running");
    let mut first = recovering(&dir, Some(First::Blank { size: 2.0 }));
    add_step(&mut first);
    rest(&mut first);
    let second = recovering(&dir, None);
    assert!(!can_restore(&second));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_copy_that_cannot_be_read_is_kept_and_says_why() {
    let dir = folder("copy-unreadable");
    crash(&dir);
    let copy = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
    std::fs::write(copy.path().join("draft.json"), "{").unwrap();
    let mut app = recovering(&dir, None);
    assert!(app.shows("Unsaved changes to an object are under Restore"));
    click_in_menu(&mut app, "Cannot be read, ");
    app.run_until(|app| app.shows("Could not restore unsaved changes"));
    app.settle();
    app.click("OK");
    rest(&mut app);
    assert_eq!(copies(&dir), 1);
    click_in_menu(&mut app, Icon::Remove.glyph());
    rest(&mut app);
    assert_eq!(copies(&dir), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Or a page closed just after saving would offer back what was saved.
#[test]
fn a_copy_goes_at_once_and_not_at_the_next_look() {
    let dir = folder("copy-at-once");
    let copies_in = dir.join("copies");
    let mut app = recovering(&copies_in, Some(First::Blank { size: 2.0 }));
    add_step(&mut app);
    rest(&mut app);
    assert_eq!(copies(&copies_in), 1);
    look_every(app.app.world_mut(), Duration::from_secs(3600));
    answer_next(Some(dir.join("mine.distill")));
    app.press(egui::Key::S, CTRL);
    rest_once(&mut app, |_| copies(&copies_in) == 0);
    std::fs::remove_dir_all(dir).unwrap();
}

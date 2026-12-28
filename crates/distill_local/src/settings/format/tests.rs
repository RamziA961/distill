//! Checks that every format of the settings file can still be read, and that none changes by accident.

use std::path::Path;

use distill_format::check;

use super::*;

/// The newest format that a released version of distill saves settings in, or 0 before the first
/// release.
const RELEASED: u32 = 0;

const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/settings/format");

#[test]
fn the_formats_are_as_described() {
    check::check(&descriptions(), RELEASED, Path::new(FOLDER));
}

/// None of the settings are the defaults, so one that is not read is noticed.
#[test]
fn saved_settings_are_read() {
    let settings = Settings {
        agents: Agents {
            enabled: false,
            max_windows: 9,
        },
    };
    let path = |number| format!("{FOLDER}/samples/v{number}.json").into();
    let save = || Stored::from(&settings).text().unwrap();
    for (path, text) in check::samples::<Newest>(RELEASED, path, save) {
        let read = Stored::read(&text).unwrap().settings().unwrap();
        assert_eq!(read, settings, "{path:?}");
    }
}

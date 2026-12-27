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
    for number in 1..=Newest::NUMBER {
        let path = format!("{FOLDER}/samples/v{number}.json");
        let text = check::sample(Path::new(&path), number, RELEASED, || {
            Stored::from(&settings).text().unwrap()
        });
        assert_eq!(
            Stored::read(&text).unwrap().settings().unwrap(),
            settings,
            "{path}"
        );
    }
}

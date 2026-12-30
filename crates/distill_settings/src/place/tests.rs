//! Tests what is the same wherever the settings are kept, with a place in memory.

use std::sync::Mutex;

use serde_json::{Value, json};

use super::*;
use crate::Agents;

/// Keeps the settings in memory.
#[derive(Default)]
struct Memory(Mutex<Option<Vec<u8>>>);

impl Memory {
    fn with(text: &str) -> Self {
        Self(Mutex::new(Some(text.into())))
    }

    /// All that is stored.
    fn stored(&self) -> Value {
        serde_json::from_slice(&self.text().unwrap().unwrap()).unwrap()
    }
}

impl SettingsPlace for Memory {
    fn text(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn replace(&self, change: &Change) -> io::Result<Vec<u8>> {
        let mut kept = self.0.lock().unwrap();
        let text = change(kept.as_deref())?;
        *kept = Some(text.clone());
        Ok(text)
    }
}

fn agents(enabled: bool, max_windows: usize) -> Settings {
    Settings {
        agents: Agents {
            enabled,
            max_windows,
        },
        ..Settings::default()
    }
}

#[test]
fn settings_are_the_defaults_until_they_change() {
    let place = Memory::default();
    let before = place.read().unwrap();
    assert_eq!(before, Settings::default());
    let after = agents(false, 4);
    assert_eq!(place.change(&before, &after).unwrap(), after);
    assert_eq!(place.read().unwrap(), after);
    // Only the change is stored, so the rest follows the defaults.
    let expected = json!({ "format": 1, "agents": { "enabled": false } });
    assert_eq!(place.stored(), expected);
}

#[test]
fn a_change_leaves_the_other_settings_alone() {
    let place = Memory::default();
    let opened = place.read().unwrap();
    place.change(&opened, &agents(false, 4)).unwrap();
    // Another window still shows the settings from before that.
    let both = place.change(&opened, &agents(true, 9)).unwrap();
    assert_eq!(both, agents(false, 9));

    let place = Memory::with(r#"{"agents": {"enabled": false, "new": 1}, "other": {"a": 2}}"#);
    place.change(&agents(false, 4), &agents(true, 4)).unwrap();
    let expected = json!({
        "format": 1,
        "agents": {"enabled": true, "new": 1},
        "other": {"a": 2},
    });
    assert_eq!(place.stored(), expected);
}

#[test]
fn a_newer_format_is_neither_read_nor_replaced() {
    let newer = r#"{"format": 2, "agents": "all"}"#;
    let place = Memory::with(newer);
    let error = place.read().unwrap_err().to_string();
    assert!(error.contains("newer version of distill"), "{error}");
    assert!(place.change(&agents(false, 4), &agents(true, 4)).is_err());
    assert_eq!(place.text().unwrap().unwrap(), newer.as_bytes());
}

/// It is not taken for the defaults, as agents may have been turned off in it.
#[test]
fn a_damaged_text_is_an_error_until_a_change_replaces_it() {
    for damaged in [
        "",
        "{",
        "[]",
        r#"{"agents": true}"#,
        r#"{"agents": {"enabled": null}}"#,
        r#"{"format": "new"}"#,
        r#"{"format": 0}"#,
    ] {
        let place = Memory::with(damaged);
        assert!(place.read().is_err(), "{damaged}");
        let on = agents(true, 4);
        assert_eq!(place.change(&agents(false, 4), &on).unwrap(), on);
        assert_eq!(place.read().unwrap(), on);
    }
}

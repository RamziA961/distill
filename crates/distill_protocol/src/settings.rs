//! The user's settings, in one small file that every window and every agent's server reads. It is
//! read again each time a setting matters, so that a change applies everywhere at once.

use std::{fs, io, path::PathBuf};

use distill_format::{Contents, Format};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

/// What agents are told while they are turned off.
pub const AGENTS_OFF: &str = "The user has turned off agents in distill's settings. Only the user \
                              can turn them on again, with the gear in distill's top bar.";

/// All settings, in a group for each topic. A new setting only needs a default. For any other
/// change, `docs/architecture/FILE_FORMATS.md` says how to keep reading the files that users
/// have.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub agents: Agents,
}

distill_format::first_format!(Settings);

/// What agents, and scripts that call the app, can do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agents {
    /// Whether they can use the app at all.
    pub enabled: bool,
    /// How many windows can be open before agents cannot open another. All windows count, but
    /// the user can always open more.
    pub max_windows: usize,
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            enabled: true,
            max_windows: 4,
        }
    }
}

/// The name of the number of the file's format in it.
const FORMAT: &str = "format";

/// What is stored in the file.
struct Json<'a>(&'a Value);

impl Contents for Json<'_> {
    type Error = io::Error;

    fn parse<T: DeserializeOwned>(&self) -> io::Result<T> {
        Ok(T::deserialize(self.0)?)
    }
}

/// Where the settings are stored.
#[derive(Clone, Debug)]
pub struct SettingsFile(PathBuf);

impl SettingsFile {
    /// The user's settings, if the platform has a folder for them.
    pub fn users() -> Option<Self> {
        Some(Self(config_folder()?.join("distill/settings.json")))
    }

    /// Uses the file at `path`, which does not have to exist.
    pub fn at(path: PathBuf) -> Self {
        Self(path)
    }

    /// The settings, which are the defaults until they are first written.
    pub fn read(&self) -> io::Result<Settings> {
        Ok(self.stored()?.0)
    }

    /// The settings, and all that is stored in the file, in the current format.
    fn stored(&self) -> io::Result<(Settings, Value)> {
        let stored: Map<String, Value> = match fs::read(&self.0) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Map::new(),
            text => serde_json::from_slice(&text?)?,
        };
        let stored = Value::Object(stored);
        // Someone who writes the file by hand may leave out the number.
        let number = match stored.get(FORMAT) {
            Some(number) => u32::deserialize(number)?,
            None => 1,
        };
        let settings: Settings = distill_format::read(number, &Json(&stored))?;
        let stored = match number == Settings::NUMBER {
            true => stored,
            false => serde_json::to_value(&settings)?,
        };
        Ok((settings, stored))
    }

    /// Saves what differs between `before` and `after`, and returns the settings as they are
    /// then. Everything else in the file stays as it is: another window may have changed it, or
    /// a newer version of distill may have added it. A damaged file is replaced,
    /// but one that a newer version of distill has written in another format is not.
    pub fn change(&self, before: &Settings, after: &Settings) -> io::Result<Settings> {
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder)?;
        }
        // Two windows that save at once take turns, so that neither undoes what the other saves.
        let lock = fs::File::create(self.0.with_extension("lock"))?;
        lock.lock()?;
        let (before, after) = (serde_json::to_value(before)?, serde_json::to_value(after)?);
        let mut changed = match self.stored() {
            Ok((_, mut stored)) => {
                copy_changes(&before, &after, &mut stored);
                stored
            }
            Err(error) if is_damaged(&error) => after,
            Err(error) => return Err(error),
        };
        changed[FORMAT] = Settings::NUMBER.into();
        // If the file is a link, such as to a folder with all of the user's settings, the file
        // that it leads to is replaced, and not the link.
        let file = fs::canonicalize(&self.0).unwrap_or_else(|_| self.0.clone());
        // Written next to it first, so that nobody reads half a file.
        let part = file.with_extension("part");
        fs::write(&part, serde_json::to_vec_pretty(&changed)?)?;
        fs::rename(part, &file)?;
        Ok(serde_json::from_value(changed)?)
    }
}

/// Whether the file could be read, but does not have settings in it.
fn is_damaged(error: &io::Error) -> bool {
    use io::ErrorKind::{InvalidData, UnexpectedEof};
    matches!(error.kind(), InvalidData | UnexpectedEof)
}

/// Sets what differs between `before` and `after` in `stored`, also inside of groups.
fn copy_changes(before: &Value, after: &Value, stored: &mut Value) {
    if before == after {
        return;
    }
    let (Value::Object(old), Value::Object(new)) = (before, after) else {
        *stored = after.clone();
        return;
    };
    if !stored.is_object() {
        *stored = json!({});
    }
    for (name, value) in new {
        let old = old.get(name).unwrap_or(&Value::Null);
        if old != value {
            copy_changes(old, value, &mut stored[name]);
        }
    }
}

/// On Linux, `XDG_CONFIG_HOME` can name another folder, but is not used. MCP clients often start
/// servers without it, and those would then miss that the user has turned agents off.
fn config_folder() -> Option<PathBuf> {
    match cfg!(target_os = "linux") {
        true => Some(dirs::home_dir()?.join(".config")),
        false => dirs::config_dir(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file in an empty folder of its own.
    fn file(name: &str) -> SettingsFile {
        let folder = format!("distill-settings-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        _ = fs::remove_dir_all(&folder);
        SettingsFile::at(folder.join("distill/settings.json"))
    }

    fn agents(enabled: bool, max_windows: usize) -> Settings {
        Settings {
            agents: Agents {
                enabled,
                max_windows,
            },
        }
    }

    #[test]
    fn settings_are_the_defaults_until_they_change() {
        let file = file("defaults");
        let before = file.read().unwrap();
        assert_eq!(before, Settings::default());
        let after = agents(false, 4);
        assert_eq!(file.change(&before, &after).unwrap(), after);
        assert_eq!(file.read().unwrap(), after);
        // Only the change is stored, so the rest follows the defaults.
        let stored: Value = serde_json::from_slice(&fs::read(&file.0).unwrap()).unwrap();
        let expected = json!({ "format": 1, "agents": { "enabled": false } });
        assert_eq!(stored, expected);
    }

    #[test]
    fn a_change_leaves_the_other_settings_alone() {
        let file = file("others");
        let opened = file.read().unwrap();
        file.change(&opened, &agents(false, 4)).unwrap();
        // Another window still shows the settings from before that.
        let both = file.change(&opened, &agents(true, 9)).unwrap();
        assert_eq!(both, agents(false, 9));

        let newer = r#"{"agents": {"enabled": false, "new": 1}, "other": {"a": 2}}"#;
        fs::write(&file.0, newer).unwrap();
        file.change(&agents(false, 4), &agents(true, 4)).unwrap();
        let stored: Value = serde_json::from_slice(&fs::read(&file.0).unwrap()).unwrap();
        let expected = json!({
            "format": 1,
            "agents": {"enabled": true, "new": 1},
            "other": {"a": 2},
        });
        assert_eq!(stored, expected);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_file_stays_a_link() {
        let (link, real) = (file("link"), file("linked"));
        real.change(&agents(true, 4), &agents(true, 2)).unwrap();
        fs::create_dir_all(link.0.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real.0, &link.0).unwrap();
        link.change(&agents(true, 2), &agents(true, 3)).unwrap();
        assert!(link.0.is_symlink());
        assert_eq!(real.read().unwrap(), agents(true, 3));
    }

    #[test]
    fn a_file_in_a_newer_format_is_neither_read_nor_replaced() {
        let file = file("newer");
        fs::create_dir_all(file.0.parent().unwrap()).unwrap();
        let newer = r#"{"format": 2, "agents": "all"}"#;
        fs::write(&file.0, newer).unwrap();
        let error = file.read().unwrap_err().to_string();
        assert!(error.contains("newer version of distill"), "{error}");
        assert!(file.change(&agents(false, 4), &agents(true, 4)).is_err());
        assert_eq!(fs::read_to_string(&file.0).unwrap(), newer);
    }

    /// It is not taken for the defaults, as agents may have been turned off in it.
    #[test]
    fn a_damaged_file_is_an_error_until_a_change_replaces_it() {
        let file = file("damaged");
        fs::create_dir_all(file.0.parent().unwrap()).unwrap();
        for damaged in [
            "",
            "{",
            "[]",
            r#"{"agents": true}"#,
            r#"{"format": "new"}"#,
            r#"{"format": 0}"#,
        ] {
            fs::write(&file.0, damaged).unwrap();
            assert!(file.read().is_err(), "{damaged}");
            let on = agents(true, 4);
            assert_eq!(file.change(&agents(false, 4), &on).unwrap(), on);
            assert_eq!(file.read().unwrap(), on);
        }
    }
}

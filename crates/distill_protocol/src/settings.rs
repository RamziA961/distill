//! The user's settings, in one small file that every window and every agent's server reads. It is
//! read again each time a setting matters, so that a change applies everywhere at once.

use std::{fs, io, path::PathBuf};

use serde::{Deserialize, Serialize};

/// What agents are told while they are turned off.
pub const AGENTS_OFF: &str = "The user has turned off agents in distill's settings. Only the user \
                              can turn them on again, with the gear in distill's top bar.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Whether agents, and scripts that call the app, can use it.
    pub agents: bool,
    /// How many windows can be open before agents cannot open another. All windows count, but
    /// the user can always open more.
    pub max_windows: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            agents: true,
            max_windows: 4,
        }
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
        match fs::read(&self.0) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
            text => Ok(serde_json::from_slice(&text?)?),
        }
    }

    pub fn write(&self, settings: &Settings) -> io::Result<()> {
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder)?;
        }
        // Written next to it first, so that nobody reads half a file.
        let part = self
            .0
            .with_extension(format!("{}.part", std::process::id()));
        fs::write(&part, serde_json::to_vec_pretty(settings)?)?;
        fs::rename(part, &self.0)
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

    #[test]
    fn settings_are_the_defaults_until_they_are_written() {
        let folder = std::env::temp_dir().join(format!("distill-settings-{}", std::process::id()));
        let file = SettingsFile::at(folder.join("distill/settings.json"));
        assert_eq!(file.read().unwrap(), Settings::default());
        let changed = Settings {
            agents: false,
            max_windows: 2,
        };
        file.write(&changed).unwrap();
        assert_eq!(file.read().unwrap(), changed);

        // A file from before a setting was added has the default for it.
        fs::write(&file.0, r#"{"agents": false}"#).unwrap();
        let read = file.read().unwrap();
        assert!(!read.agents);
        assert_eq!(read.max_windows, Settings::default().max_windows);

        // A broken one is not taken for the defaults, as agents may have been turned off in it.
        fs::write(&file.0, "{").unwrap();
        assert!(file.read().is_err());
        fs::remove_dir_all(folder).unwrap();
    }
}

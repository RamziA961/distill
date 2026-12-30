//! The user's settings, in one small file that every window and every agent's server reads. It is
//! read again each time a setting matters, so that a change applies everywhere at once.

use std::{fs, io, path::PathBuf};

use distill_settings::{Change, SettingsPlace};

use crate::folders;

/// What agents are told while they are turned off.
pub const AGENTS_OFF: &str = "The user has turned off agents in distill's settings. Only the user \
                              can turn them on again, with the gear in distill's top bar.";

/// Where the settings are stored.
#[derive(Clone, Debug)]
pub struct SettingsFile(PathBuf);

impl SettingsFile {
    /// The user's settings, if the platform has a folder for them.
    pub fn users() -> Option<Self> {
        Some(Self(folders::settings()?.join("settings.json")))
    }

    /// Uses the file at `path`, which does not have to exist.
    pub fn at(path: PathBuf) -> Self {
        Self(path)
    }
}

impl SettingsPlace for SettingsFile {
    fn text(&self) -> io::Result<Option<Vec<u8>>> {
        match fs::read(&self.0) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            text => text.map(Some),
        }
    }

    fn replace(&self, change: &Change) -> io::Result<Vec<u8>> {
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder)?;
        }
        // Two windows that save at once take turns.
        let lock = fs::File::create(self.0.with_extension("lock"))?;
        lock.lock()?;
        let text = change(self.text()?.as_deref())?;
        // If the file is a link, such as to a folder with all of the user's settings, the file
        // that it leads to is replaced, and not the link.
        let file = fs::canonicalize(&self.0).unwrap_or_else(|_| self.0.clone());
        // Written next to it first, so that nobody reads half a file.
        let part = file.with_extension("part");
        fs::write(&part, &text)?;
        fs::rename(part, &file)?;
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use distill_settings::{Agents, Settings};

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
            ..Settings::default()
        }
    }

    #[test]
    fn settings_are_kept_in_the_file() {
        let file = file("kept");
        assert_eq!(file.text().unwrap(), None);
        file.change(&agents(true, 4), &agents(false, 4)).unwrap();
        assert_eq!(file.read().unwrap(), agents(false, 4));
        assert_eq!(file.text().unwrap(), Some(fs::read(&file.0).unwrap()));

        let refused = file.replace(&|_| Err(io::Error::other("refused")));
        assert!(refused.is_err());
        assert_eq!(file.read().unwrap(), agents(false, 4));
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
}

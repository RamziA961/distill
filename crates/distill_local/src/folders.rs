//! The folders in which distill keeps its files. This is the only place that knows them, and how
//! they differ between systems, so that the app and its clients always agree.
//!
//! | Folder | Linux | macOS | Windows |
//! | --- | --- | --- | --- |
//! | [`settings`] | `~/.config` | `~/Library/Application Support` | `%APPDATA%` |
//! | [`windows`] | `/run/user/<id>` | `~/Library/Application Support` | `%LOCALAPPDATA%` |
//! | [`recovery`] | `~/.local/share` | `~/Library/Application Support` | `%LOCALAPPDATA%` |
//! | [`output`], the spare one | `~/.cache` | `~/Library/Caches` | `%LOCALAPPDATA%` |
//!
//! Each is a folder in `distill` in the one that the table names. None of them has to exist yet.
//! They are `None` if the system has no such folder. A browser has none at all, so this module
//! is not there.

use std::path::{Path, PathBuf};

/// The name of distill's own folder in each of the user's folders.
const OURS: &str = "distill";

/// Where the user's settings are.
///
/// On Linux, `XDG_CONFIG_HOME` can name another folder, but is not used. MCP clients often start
/// servers without it, and those would then miss that the user has turned agents off.
pub fn settings() -> Option<PathBuf> {
    let folder = match cfg!(target_os = "linux") {
        true => dirs::home_dir()?.join(".config"),
        false => dirs::config_dir()?,
    };
    Some(folder.join(OURS))
}

/// Where the open windows note themselves, so that clients find them.
pub fn windows() -> Option<PathBuf> {
    let folder = runtime().or_else(dirs::data_local_dir)?;
    Some(folder.join(OURS).join("windows"))
}

/// Where the copies of unsaved objects are.
pub fn recovery() -> Option<PathBuf> {
    Some(dirs::data_local_dir()?.join(OURS).join("recovery"))
}

/// Where exports and pictures go if nobody says where, best first. The first is `temp` in the
/// folder in which the app runs. The second is for when the app cannot write there, such as when
/// it was started from a menu. It is the user's own, unlike [`temporary`], which all users can
/// share.
pub fn output() -> Vec<PathBuf> {
    let here = std::path::absolute("temp").ok();
    let spare = dirs::cache_dir().map(|cache| cache.join(OURS).join("output"));
    here.into_iter().chain(spare).collect()
}

/// The path of a file called `name` that is only needed for a moment. All programs share this
/// folder, so the name has to be one that no other uses.
pub fn temporary(name: impl AsRef<Path>) -> PathBuf {
    std::env::temp_dir().join(name)
}

/// The folder that Linux keeps for what the user's programs need while they run. Other systems
/// have none.
///
/// `XDG_RUNTIME_DIR` names it, but is not used. MCP clients often start servers without it, and
/// those have to look in the same folder as the app.
pub fn runtime() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let user = std::fs::metadata("/proc/self").ok()?.uid();
        let folder = PathBuf::from(format!("/run/user/{user}"));
        folder.is_dir().then_some(folder)
    }
    #[cfg(not(target_os = "linux"))]
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// If two were the same, their files would get in each other's way.
    #[test]
    fn every_folder_is_distills_own_and_no_other() {
        let mut folders: Vec<PathBuf> = [settings(), windows(), recovery(), output().pop()]
            .into_iter()
            .flatten()
            .collect();
        for folder in &folders {
            assert!(folder.is_absolute(), "{}", folder.display());
            assert!(
                folder.iter().any(|part| part == OURS),
                "{}",
                folder.display()
            );
        }
        let all = folders.len();
        folders.sort();
        folders.dedup();
        assert_eq!(folders.len(), all, "{folders:?}");
    }
}

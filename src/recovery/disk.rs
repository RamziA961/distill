//! Recovery copies on disk: each in a folder of its own, in one folder for them all. A file in
//! it is held locked for as long as the app runs, however it ends.

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::files;

/// Held locked.
const LOCK: &str = "lock";

/// The folder every app's copies are in.
#[derive(Clone)]
pub struct Place(PathBuf);

/// A copy's folder, no other app's while this is held.
pub struct Folder {
    path: PathBuf,
    _lock: File,
}

impl Place {
    /// The user's, if the platform has one.
    pub fn users() -> Option<Self> {
        Some(Self(dirs::data_local_dir()?.join("distill/recovery")))
    }

    /// `folder`, made when it is first needed.
    #[cfg(test)]
    pub fn in_folder(folder: PathBuf) -> Self {
        Self(folder)
    }

    /// The names of the copies' folders.
    pub async fn names(&self) -> io::Result<Vec<String>> {
        let folders = match std::fs::read_dir(&self.0) {
            // There is none before the first copy.
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            folders => folders?,
        };
        let names = folders.flatten().map(|folder| folder.file_name());
        Ok(names.filter_map(|name| name.into_string().ok()).collect())
    }

    /// A new folder called `name`.
    pub async fn create(&self, name: &str) -> io::Result<Folder> {
        std::fs::create_dir_all(&self.0)?;
        let path = self.0.join(name);
        std::fs::create_dir(&path)?;
        let folder = self
            .hold(name)
            .await
            .and_then(|folder| folder.ok_or_else(|| io::Error::other("another app holds it")))
            // Or each try would leave one more.
            .inspect_err(|_| _ = std::fs::remove_dir_all(&path))?;
        // Another app starting may have found it before it was locked, and removed it. The next
        // try makes another.
        if !path.join(LOCK).try_exists()? {
            return Err(io::Error::other("another app removed it"));
        }
        Ok(folder)
    }

    /// The folder called `name`, or `None` if another app holds it.
    pub async fn hold(&self, name: &str) -> io::Result<Option<Folder>> {
        let path = self.0.join(name);
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.join(LOCK))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Folder { path, _lock: lock })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => Err(error),
        }
    }
}

impl Folder {
    /// What the file `name` holds, if there is one.
    pub async fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(self.path.join(name)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            contents => contents.map(Some),
        }
    }

    /// Writes the file `name`, whole or not at all.
    pub async fn write(&self, name: &str, contents: &[u8]) -> io::Result<()> {
        files::replace(&self.path.join(name), contents)
    }

    /// Removes the file `name`, if there is one.
    pub async fn remove_file(&self, name: &str) -> io::Result<()> {
        gone(std::fs::remove_file(self.path.join(name)))
    }

    /// Removes it with all that is in it. If that fails it can be tried again.
    pub async fn remove(&self) -> io::Result<()> {
        gone(std::fs::remove_dir_all(&self.path))
    }

    /// Where it is, as the user is told it.
    pub fn place(&self) -> String {
        self.path.display().to_string()
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// What was removed may have been gone already.
fn gone(removed: io::Result<()>) -> io::Result<()> {
    removed.or_else(|error| match error.kind() {
        io::ErrorKind::NotFound => Ok(()),
        _ => Err(error),
    })
}

/// `path` in full, as the app may next start in another folder.
pub fn in_full(path: &Path) -> io::Result<PathBuf> {
    std::path::absolute(path)
}

/// When the file at `path` was last written, if there is one.
pub fn written(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

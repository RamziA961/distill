//! Recovery copies on disk. Each has a folder of its own, and all of these are in one folder. A
//! file in each folder is locked for as long as the app runs. However the app ends, the lock is
//! released.

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

use distill_local::folders;

use crate::files;

/// The file that is locked.
const LOCK: &str = "lock";

/// The folder that contains the copies of every app.
#[derive(Clone)]
pub struct Place(PathBuf);

/// The folder of a copy. While this exists, no other app can use the folder.
pub struct Folder {
    path: PathBuf,
    _lock: File,
}

impl Place {
    /// The user's folder for this, if the platform has one.
    pub fn users() -> Option<Self> {
        Some(Self(folders::recovery()?))
    }

    /// Uses `folder`, which is created when it is first needed.
    #[cfg(test)]
    pub fn in_folder(folder: PathBuf) -> Self {
        Self(folder)
    }

    /// The names of the copies' folders.
    pub async fn names(&self) -> io::Result<Vec<String>> {
        let folders = match std::fs::read_dir(&self.0) {
            // The folder does not exist before the first copy.
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            folders => folders?,
        };
        let names = folders.flatten().map(|folder| folder.file_name());
        Ok(names.filter_map(|name| name.into_string().ok()).collect())
    }

    /// Creates a new folder with the name `name`.
    pub async fn create(&self, name: &str) -> io::Result<Folder> {
        std::fs::create_dir_all(&self.0)?;
        let path = self.0.join(name);
        std::fs::create_dir(&path)?;
        let folder = self
            .hold(name)
            .await
            .and_then(|folder| folder.ok_or_else(|| io::Error::other("another app holds it")))
            // Otherwise, every attempt would leave another folder behind.
            .inspect_err(|_| _ = std::fs::remove_dir_all(&path))?;
        // Another app may have started and found the folder before it was locked, and removed
        // it. The next attempt then creates another one.
        if !path.join(LOCK).try_exists()? {
            return Err(io::Error::other("another app removed it"));
        }
        Ok(folder)
    }

    /// Holds the folder with the name `name`. Returns `None` if another app is holding it.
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
    /// The content of the file `name`, if it exists.
    pub async fn read(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(self.path.join(name)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            contents => contents.map(Some),
        }
    }

    /// Writes the file `name`, either completely or not at all.
    pub async fn write(&self, name: &str, contents: &[u8]) -> io::Result<()> {
        files::replace(&self.path.join(name), contents)
    }

    /// Removes the file `name`, if it exists.
    pub async fn remove_file(&self, name: &str) -> io::Result<()> {
        gone(std::fs::remove_file(self.path.join(name)))
    }

    /// Removes the folder and everything in it. If this fails, it can be tried again.
    pub async fn remove(&self) -> io::Result<()> {
        gone(std::fs::remove_dir_all(&self.path))
    }

    /// Where the folder is, as text for the user.
    pub fn place(&self) -> String {
        self.path.display().to_string()
    }

    /// Where the folder is.
    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// It is not an error if what should be removed does not exist any more.
fn gone(removed: io::Result<()>) -> io::Result<()> {
    removed.or_else(|error| match error.kind() {
        io::ErrorKind::NotFound => Ok(()),
        _ => Err(error),
    })
}

/// The full version of `path`, because the app may start in another folder the next time.
pub fn in_full(path: &Path) -> io::Result<PathBuf> {
    std::path::absolute(path)
}

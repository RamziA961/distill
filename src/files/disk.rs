//! Files on disk.

use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use bevy::tasks::IoTaskPool;
use distill_core::parallel;
use rfd::{AsyncFileDialog, FileHandle};

use super::Picking;

/// A file picked to be read.
pub struct Picked {
    pub path: PathBuf,
}

impl Picked {
    /// What it holds now, which may not be what it held when it was picked.
    pub fn read(self) -> io::Result<Vec<u8>> {
        std::fs::read(self.path)
    }
}

/// Has `dialog` ask for a file to read.
pub fn pick_to_read(dialog: AsyncFileDialog) -> Picking<Picked> {
    let picked = dialog.pick_file();
    Picking(IoTaskPool::get().spawn(async move {
        let path = path(picked.await)?;
        Some(Picked { path })
    }))
}

/// Has `dialog` ask where to write a file, suggesting `name`.
pub fn pick_to_write(dialog: AsyncFileDialog, name: String) -> Picking<PathBuf> {
    let picked = dialog.set_file_name(name).save_file();
    Picking(IoTaskPool::get().spawn(async move { path(picked.await) }))
}

fn path(picked: Option<FileHandle>) -> Option<PathBuf> {
    Some(picked?.path().to_path_buf())
}

/// Whether the file at `path` was written after `then`.
pub fn is_written_since(path: &Path, then: SystemTime) -> bool {
    let written = std::fs::metadata(path).and_then(|file| file.modified());
    written.is_ok_and(|written| written > then)
}

/// Writes `contents` to `path`, as [`write_whole`] does.
pub fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    write_whole(path, |file| file.write_all(contents))
}

/// Writes what `write` does to `path`, beside and then moved over what is there, so a failed
/// write leaves that whole.
fn write_whole(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    let written = || {
        let mut file = BufWriter::new(File::create(&partial)?);
        write(&mut file)?;
        file.flush()?;
        std::fs::rename(&partial, path)
    };
    written().inspect_err(|_| _ = std::fs::remove_file(&partial))
}

/// Shows `title` in the browser's tab: here, there is none.
pub fn show_in_tab(_title: &str, _unsaved: bool) {}

/// Where files written to `folder` are, as the user is told it.
pub fn place(folder: &Path) -> String {
    folder.display().to_string()
}

/// What `item`, such as writing a file, gives for each number under `count`, in order.
pub async fn each_while_drawing<T: Send>(count: u32, item: impl Fn(u32) -> T + Sync) -> Vec<T> {
    parallel::each(count, item)
}

/// A folder files are written into.
pub struct Folder(PathBuf);

impl Folder {
    /// The folder at `path`, made if it is not there.
    pub fn create(path: PathBuf) -> io::Result<Self> {
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Writes the file `name` with what `write` puts in it. Files can be written side by side.
    pub fn write(
        &self,
        name: &str,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        write_whole(&self.0.join(name), write)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_that_fails_leaves_the_file_as_it_was() {
        let dir = std::env::temp_dir().join(format!("distill-whole-{}", std::process::id()));
        let folder = Folder::create(dir.clone()).unwrap();
        folder.write("a", |out| out.write_all(b"before")).unwrap();
        let failed = folder.write("a", |out| {
            out.write_all(b"half")?;
            Err(io::Error::other("no more room"))
        });
        assert!(failed.is_err());
        assert_eq!(std::fs::read(dir.join("a")).unwrap(), b"before");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

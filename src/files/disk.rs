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

use super::{Mark, Picking, writer::Marking};

/// A file that was picked for reading.
pub struct Picked {
    pub path: PathBuf,
}

impl Picked {
    /// The file's current content, which may have changed since it was picked.
    pub fn read(self) -> io::Result<Vec<u8>> {
        std::fs::read(self.path)
    }
}

/// Uses `dialog` to ask for a file to read.
pub fn pick_to_read(dialog: AsyncFileDialog) -> Picking<Picked> {
    let picked = dialog.pick_file();
    Picking(IoTaskPool::get().spawn(async move {
        let path = path(picked.await)?;
        Some(Picked { path })
    }))
}

/// Uses `dialog` to ask where to write a file, and suggests `name`.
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

/// Writes `contents` to `path`, which is a file of the app itself, in the same way as
/// [`write_whole`].
pub fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    write_whole(path, |file| file.write_all(contents), || Ok(())).map(|_| ())
}

/// Writes the output of `write` to `path`. It first goes into a file next to it, which is then
/// moved to `path`. If writing fails, the file that was there before is still intact.
/// Just before that, `check` can still stop it.
/// The user's files are written with a [`super::Writer`] instead, which calls this.
pub(super) fn write_whole(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    check: impl FnOnce() -> io::Result<()>,
) -> io::Result<Mark> {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    let written = || {
        let mut file = Marking::new(BufWriter::new(File::create(&partial)?));
        write(&mut file)?;
        file.flush()?;
        let (file, mark) = file.finish();
        // The time of the last write is only final once the file is closed.
        drop(file);
        check()?;
        std::fs::rename(&partial, path)?;
        Ok(mark)
    };
    written().inspect_err(|_| _ = std::fs::remove_file(&partial))
}

/// Shows `title` in the browser's tab. On disk there is no browser, so this does nothing.
pub fn show_in_tab(_title: &str, _unsaved: bool) {}

/// Where the files written to `folder` are, as text for the user.
pub fn place(folder: &Path) -> String {
    folder.display().to_string()
}

/// Calls `item`, which may for example write a file, for each number below `count`. Returns the
/// results in order.
pub async fn each_while_drawing<T: Send>(count: u32, item: impl Fn(u32) -> T + Sync) -> Vec<T> {
    parallel::each(count, item)
}

/// Creates the folder `path` if it does not exist.
pub fn create_folder(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_that_fails_leaves_the_file_as_it_was() {
        let dir = std::env::temp_dir().join(format!("distill-whole-{}", std::process::id()));
        create_folder(&dir).unwrap();
        replace(&dir.join("a"), b"before").unwrap();
        let failed = write_whole(
            &dir.join("a"),
            |out| {
                out.write_all(b"half")?;
                Err(io::Error::other("no more room"))
            },
            || Ok(()),
        );
        assert!(failed.is_err());
        assert_eq!(std::fs::read(dir.join("a")).unwrap(), b"before");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

//! Files on disk.

use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

use bevy::tasks::IoTaskPool;
use distill_core::parallel;
use rfd::{AsyncFileDialog, FileHandle};

use super::{Opened, Picking};

/// Has `dialog` ask for a file to read.
pub fn pick_to_read(dialog: AsyncFileDialog) -> Picking<Opened> {
    let picked = dialog.pick_file();
    Picking(IoTaskPool::get().spawn(async move {
        let path = path(picked.await)?;
        let contents = std::fs::read(&path);
        Some(Opened { path, contents })
    }))
}

/// Has `dialog` ask where to write a file, suggesting `name`.
pub fn pick_to_write(dialog: AsyncFileDialog, name: String) -> Picking<PathBuf> {
    let picked = dialog.set_file_name(name).save_file();
    Picking(IoTaskPool::get().spawn(async move { path(picked.await) }))
}

/// Has `dialog` ask for a folder.
pub fn pick_folder(dialog: AsyncFileDialog) -> Picking<PathBuf> {
    let picked = dialog.pick_folder();
    Picking(IoTaskPool::get().spawn(async move { path(picked.await) }))
}

fn path(picked: Option<FileHandle>) -> Option<PathBuf> {
    Some(picked?.path().to_path_buf())
}

/// Writes `text` to `path`, beside and then moved over what is there, so a failed write
/// leaves that whole.
pub fn replace(path: &Path, text: &str) -> io::Result<()> {
    let partial = path.with_extension("ron.partial");
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, path)
}

/// Shows `title` in the browser's tab: here, there is none.
pub fn show_in_tab(_title: &str, _unsaved: bool) {}

/// Where files written to `folder` are, as the user is told it.
pub fn place(folder: &Path) -> String {
    folder.display().to_string()
}

/// What `item`, such as writing a file, gives for each number under `count`, in order.
pub async fn each<T: Send>(count: u32, item: impl Fn(u32) -> T + Sync) -> Vec<T> {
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
        let mut file = BufWriter::new(File::create(self.0.join(name))?);
        write(&mut file)?;
        file.flush()
    }

    /// Hands the files over once all are written: here, they already are.
    pub fn finish(self) -> io::Result<()> {
        Ok(())
    }
}

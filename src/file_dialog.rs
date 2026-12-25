//! The system's file dialogs, open beside the app until they are answered.

use std::path::{Path, PathBuf};

use bevy::tasks::{IoTaskPool, Task, block_on, poll_once};
use rfd::{AsyncFileDialog, FileHandle};

/// A dialog showing `folder` first, or whichever the system picks.
pub fn starting_in(folder: Option<&Path>) -> AsyncFileDialog {
    let dialog = AsyncFileDialog::new();
    match folder {
        Some(folder) => dialog.set_directory(folder),
        None => dialog,
    }
}

/// A dialog that is open.
pub struct Picking(Task<Option<PathBuf>>);

impl Picking {
    /// Opens the dialog that `picked` waits for.
    pub fn new(picked: impl Future<Output = Option<FileHandle>> + Send + 'static) -> Self {
        let path = async move { picked.await.map(|handle| handle.path().to_path_buf()) };
        Self(IoTaskPool::get().spawn(path))
    }

    /// What was picked, or `None` within if it was cancelled, once it is answered. To be
    /// asked no more after that.
    pub fn answer(&mut self) -> Option<Option<PathBuf>> {
        block_on(poll_once(&mut self.0))
    }
}

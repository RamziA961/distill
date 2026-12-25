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

/// Whether there are files to pick. Not in a browser, so far.
pub const HAS_FILES: bool = !cfg!(target_family = "wasm");

/// What to say when asked for a file while there are none.
pub const NO_FILES: &str = "Opening, saving and exporting do not work in the browser yet.";

/// A dialog that is open.
pub struct Picking(Task<Option<PathBuf>>);

impl Picking {
    /// Opens the dialog that `picked` waits for.
    #[cfg(not(target_family = "wasm"))]
    pub fn new(picked: impl Future<Output = Option<FileHandle>> + Send + 'static) -> Self {
        let path = async move { picked.await.map(|handle| handle.path().to_path_buf()) };
        Self(IoTaskPool::get().spawn(path))
    }

    /// Cancelled at once: a browser's files have no path.
    #[cfg(target_family = "wasm")]
    pub fn new(_: impl Future<Output = Option<FileHandle>>) -> Self {
        Self(IoTaskPool::get().spawn(async { None }))
    }

    /// Has `dialog` ask for a folder, which a browser's cannot.
    pub fn folder(dialog: AsyncFileDialog) -> Self {
        #[cfg(not(target_family = "wasm"))]
        let picked = dialog.pick_folder();
        #[cfg(target_family = "wasm")]
        let picked = dialog.pick_file();
        Self::new(picked)
    }

    /// What was picked, or `None` within if it was cancelled, once it is answered. To be
    /// asked no more after that.
    pub fn answer(&mut self) -> Option<Option<PathBuf>> {
        block_on(poll_once(&mut self.0))
    }
}

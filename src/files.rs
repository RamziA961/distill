//! The user's files: on disk, picked in the system's file dialogs; in a browser, uploaded and
//! downloaded, where a path is only a file's name. Dialogs are open beside the app until they
//! are answered.

use std::{
    io,
    path::{Path, PathBuf},
};

use bevy::tasks::{Task, block_on, poll_once};
use rfd::AsyncFileDialog;

#[cfg(target_family = "wasm")]
mod browser;
#[cfg(not(target_family = "wasm"))]
#[cfg_attr(test, allow(dead_code))]
mod disk;
mod pack;
#[cfg(test)]
pub mod scripted;

pub use pack::Pack;

// Each has the same functions.
#[cfg(target_family = "wasm")]
pub use browser::*;
#[cfg(not(target_family = "wasm"))]
pub use disk::*;
// In place of those that open the system's.
#[cfg(test)]
pub use scripted::{pick_to_read, pick_to_write};

/// Whether files are on disk, and not uploaded and downloaded.
pub const ON_DISK: bool = !cfg!(target_family = "wasm");

/// A dialog showing `folder` first, or whichever the system picks.
pub fn starting_in(folder: Option<&Path>) -> AsyncFileDialog {
    let dialog = AsyncFileDialog::new();
    match folder {
        Some(folder) => dialog.set_directory(folder),
        None => dialog,
    }
}

/// A file picked to be read.
pub struct Opened {
    pub path: PathBuf,
    pub contents: io::Result<Vec<u8>>,
}

/// A dialog that is open, to pick a `T`.
pub struct Picking<T>(Task<Option<T>>);

impl<T: 'static> Picking<T> {
    /// What was picked, or `None` within if it was cancelled, once it is answered. To be
    /// asked no more after that.
    pub fn answer(&mut self) -> Option<Option<T>> {
        block_on(poll_once(&mut self.0))
    }
}

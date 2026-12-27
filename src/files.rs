//! The user's files. On disk, they are picked in the system's file dialogs. In a browser, they
//! are uploaded and downloaded, and a path is only a file's name. The app keeps running while a
//! dialog is open.

use std::path::Path;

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
mod writer;

pub use pack::Pack;
pub use writer::{ClaimError, Mark, Marks, Writer};

// Both modules have the same functions.
#[cfg(target_family = "wasm")]
pub use browser::*;
#[cfg(not(target_family = "wasm"))]
pub use disk::*;
// These replace the functions that open the system's dialogs.
#[cfg(test)]
pub use scripted::{pick_to_read, pick_to_write};

/// Whether files are on disk, as opposed to being uploaded and downloaded.
pub const ON_DISK: bool = !cfg!(target_family = "wasm");

/// A dialog that starts in `folder`, or in a folder that the system picks.
pub fn starting_in(folder: Option<&Path>) -> AsyncFileDialog {
    let dialog = AsyncFileDialog::new();
    match folder {
        Some(folder) => dialog.set_directory(folder),
        None => dialog,
    }
}

/// An open dialog in which the user picks a `T`.
pub struct Picking<T>(Task<Option<T>>);

impl<T: 'static> Picking<T> {
    /// What the user picked, once the dialog has been answered. The inner value is `None` if it
    /// was cancelled. This must not be called again after it has returned an answer.
    pub fn answer(&mut self) -> Option<Option<T>> {
        block_on(poll_once(&mut self.0))
    }
}

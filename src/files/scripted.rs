//! File dialogs that tests answer. None is ever opened.

use std::{cell::RefCell, collections::VecDeque, path::PathBuf};

use bevy::tasks::IoTaskPool;
use rfd::AsyncFileDialog;

use super::{Opened, Picking};

thread_local! {
    /// What is picked in the dialogs to come, or `None` to cancel. Each test has a thread of
    /// its own, which its app's systems run on.
    static ANSWERS: RefCell<VecDeque<Option<PathBuf>>> = RefCell::default();
    static SUGGESTED: RefCell<Option<String>> = RefCell::default();
}

/// Has the next dialog answered with `path`, or cancelled.
pub fn answer_next(path: Option<PathBuf>) {
    ANSWERS.with_borrow_mut(|answers| answers.push_back(path));
}

/// The name the last dialog to write a file suggested.
pub fn suggested() -> Option<String> {
    SUGGESTED.take()
}

pub fn pick_to_read(_: AsyncFileDialog) -> Picking<Opened> {
    picked(|path| Opened {
        contents: std::fs::read(&path),
        path,
    })
}

pub fn pick_to_write(_: AsyncFileDialog, name: String) -> Picking<PathBuf> {
    SUGGESTED.set(Some(name));
    picked(|path| path)
}

pub fn pick_folder(_: AsyncFileDialog) -> Picking<PathBuf> {
    picked(|path| path)
}

/// A dialog already answered, so a test need not wait for it.
fn picked<T: Send + 'static>(of: impl FnOnce(PathBuf) -> T) -> Picking<T> {
    let answer = ANSWERS.with_borrow_mut(VecDeque::pop_front);
    let answer = answer
        .expect("a dialog opened that the test does not answer")
        .map(of);
    let task = IoTaskPool::get().spawn(async { answer });
    while !task.is_finished() {
        std::thread::yield_now();
    }
    Picking(task)
}

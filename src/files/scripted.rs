//! File dialogs that are answered by tests. No real dialog is ever opened.

use std::{
    cell::RefCell,
    collections::VecDeque,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
};

use bevy::tasks::IoTaskPool;
use rfd::AsyncFileDialog;

use super::{Picked, Picking};

thread_local! {
    /// What the next dialogs will pick, or `None` to cancel. Each test has its own thread, on
    /// which the systems of its app run.
    static ANSWERS: RefCell<VecDeque<Option<PathBuf>>> = RefCell::default();
    /// Keeps the next dialog open until something is sent.
    static HELD: RefCell<Option<Receiver<()>>> = RefCell::default();
    static SUGGESTED: RefCell<Option<String>> = RefCell::default();
}

/// Makes the next dialog answer with `path`, or cancels it if that is `None`.
pub fn answer_next(path: Option<PathBuf>) {
    ANSWERS.with_borrow_mut(|answers| answers.push_back(path));
}

/// Keeps the next dialog open until something is sent to the sender that this returns. The
/// dialog then answers with `path`.
pub fn answer_later(path: PathBuf) -> Sender<()> {
    let (answer, held) = mpsc::channel();
    HELD.set(Some(held));
    answer_next(Some(path));
    answer
}

/// The name that was suggested by the last dialog for writing a file.
pub fn suggested() -> Option<String> {
    SUGGESTED.take()
}

/// Stands in for the dialog that asks which file to read.
pub fn pick_to_read(_: AsyncFileDialog) -> Picking<Picked> {
    picked(|path| Picked { path })
}

/// Stands in for the dialog that asks where to write a file, and keeps the suggested `name`.
pub fn pick_to_write(_: AsyncFileDialog, name: String) -> Picking<PathBuf> {
    SUGGESTED.set(Some(name));
    picked(|path| path)
}

/// A dialog that has already been answered, so that a test does not have to wait for it.
fn picked<T: Send + 'static>(of: impl FnOnce(PathBuf) -> T) -> Picking<T> {
    let answer = ANSWERS.with_borrow_mut(VecDeque::pop_front);
    let answer = answer
        .expect("a dialog opened that the test does not answer")
        .map(of);
    if let Some(held) = HELD.take() {
        return Picking(IoTaskPool::get().spawn(async move {
            _ = held.recv();
            answer
        }));
    }
    let task = IoTaskPool::get().spawn(async { answer });
    while !task.is_finished() {
        std::thread::yield_now();
    }
    Picking(task)
}

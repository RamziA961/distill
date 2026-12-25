//! File dialogs that tests answer. None is ever opened.

use std::{
    cell::RefCell,
    collections::VecDeque,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
};

use bevy::tasks::IoTaskPool;
use rfd::AsyncFileDialog;

use super::{Opened, Picking};

thread_local! {
    /// What is picked in the dialogs to come, or `None` to cancel. Each test has a thread of
    /// its own, which its app's systems run on.
    static ANSWERS: RefCell<VecDeque<Option<PathBuf>>> = RefCell::default();
    /// Has the next dialog stay open until something is sent.
    static HELD: RefCell<Option<Receiver<()>>> = RefCell::default();
    static SUGGESTED: RefCell<Option<String>> = RefCell::default();
}

/// Has the next dialog answered with `path`, or cancelled.
pub fn answer_next(path: Option<PathBuf>) {
    ANSWERS.with_borrow_mut(|answers| answers.push_back(path));
}

/// Has the next dialog answered with `path` once something is sent to what this gives, and
/// stay open until then.
pub fn answer_later(path: PathBuf) -> Sender<()> {
    let (answer, held) = mpsc::channel();
    HELD.set(Some(held));
    answer_next(Some(path));
    answer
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

/// A dialog already answered, so a test need not wait for it.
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

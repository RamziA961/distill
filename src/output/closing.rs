//! Tells an export that distill is closing.

use std::{
    future::poll_fn,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
};

use crate::error::UserError;

/// Whether distill is closing. All copies of one say the same.
///
/// Files that are being written should be finished then, but not a mesh with sharp edges that is
/// still being made. That can take minutes or hours, and distill would not close until it was done.
#[derive(Clone, Default)]
pub struct Closing(Arc<AtomicBool>);

impl Closing {
    /// Says that distill is closing.
    pub fn begin(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Waits until distill is closing, and returns the error to end with. Race this against the work
    /// that should stop then. It looks again whenever that work pauses.
    pub async fn begun(&self) -> UserError {
        poll_fn(|_| match self.0.load(Ordering::Relaxed) {
            true => Poll::Ready(closed_first()),
            false => Poll::Pending,
        })
        .await
    }
}

/// What an export ends with if distill was closed before it wrote anything.
pub fn closed_first() -> UserError {
    UserError::new("Nothing was exported: distill was closed first.")
}

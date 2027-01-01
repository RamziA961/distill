//! Stops an export early, because distill is closing or an agent has cancelled the export.

use std::{
    future::poll_fn,
    sync::{Arc, OnceLock},
    task::Poll,
};

use crate::error::UserError;

/// Asks an export to stop, and says why. Clones share the same request, so one can be kept to stop the
/// export while the export itself holds another.
///
/// Only making a mesh with sharp edges can be stopped, because that can take minutes or hours. All
/// other exports take seconds and simply finish, and so do files that are already being written.
#[derive(Clone, Default)]
pub struct Stop(Arc<OnceLock<UserError>>);

impl Stop {
    /// Asks the export to stop, and to end with the error `why`. Only the first reason counts.
    pub fn ask(&self, why: UserError) {
        _ = self.0.set(why);
    }

    /// Waits until the export should stop, and returns the error to end with. Race this against the
    /// work that should stop then. It looks again whenever that work pauses.
    pub async fn asked(&self) -> UserError {
        poll_fn(|_| match self.0.get() {
            Some(why) => Poll::Ready(why.clone()),
            None => Poll::Pending,
        })
        .await
    }
}

//! Keeps a list of the work that windows are still doing for an agent. When the agent leaves, the
//! server cancels everything on it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use distill_local::connection::WindowId;
use distill_protocol::Work;

/// A list of unfinished work, each with the window that does it. Clones share the same list.
#[derive(Clone, Debug, Default)]
pub struct Unfinished(Arc<Mutex<Vec<(WindowId, Work)>>>);

impl Unfinished {
    /// Adds `work`, which `window` has started.
    pub fn add(&self, window: WindowId, work: Work) {
        self.all().push((window, work));
    }

    /// Removes `work`, for example because it has ended.
    pub fn remove(&self, window: WindowId, work: Work) {
        self.all()
            .retain(|unfinished| *unfinished != (window, work));
    }

    /// Empties the list and returns what was on it. The newest work comes first, because it is the
    /// least likely to be done already.
    pub fn take(&self) -> impl ExactSizeIterator<Item = (WindowId, Work)> + use<> {
        std::mem::take(&mut *self.all()).into_iter().rev()
    }

    fn all(&self) -> MutexGuard<'_, Vec<(WindowId, Work)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

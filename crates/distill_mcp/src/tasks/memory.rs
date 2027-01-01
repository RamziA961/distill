//! Keeps tasks in the memory of this process. That is enough for a server on the user's own computer,
//! which has one agent and ends with it.

use std::{
    collections::HashMap,
    io,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use super::{SavedTask, TaskStore};

/// See the [module](self).
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, Entry>>);

struct Entry {
    task: SavedTask,
    /// When the task was first saved.
    since: Instant,
}

impl Entry {
    fn is_over(&self) -> bool {
        (self.task.shown.task.ttl_ms)
            .is_some_and(|lives| self.since.elapsed() > Duration::from_millis(lives))
    }
}

impl MemoryStore {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TaskStore for MemoryStore {
    fn save(&self, task: SavedTask) -> io::Result<()> {
        let mut entries = self.entries();
        entries.retain(|_, entry| !entry.is_over());
        match entries.get_mut(task.id()) {
            Some(entry) if entry.task.has_ended() => {}
            Some(entry) => entry.task = task,
            None => {
                let since = Instant::now();
                entries.insert(task.id().to_string(), Entry { task, since });
            }
        }
        Ok(())
    }

    fn get(&self, id: &str) -> io::Result<Option<SavedTask>> {
        Ok(self.entries().get(id).map(|entry| entry.task.clone()))
    }
}

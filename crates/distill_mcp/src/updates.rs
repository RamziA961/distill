//! Tells the agent's program what a tool is waiting for, while it waits.

use std::time::{Duration, Instant};

/// How long a tool waits before it says so, and between one update and the next. Most waits are
/// over sooner.
const EVERY: Duration = Duration::from_secs(1);

/// Passes on how many seconds the tool has worked, and what it waits for.
type Tell = dyn FnMut(f64, &str) + Send;

/// The updates of one tool call.
pub struct Updates {
    send: Box<Tell>,
    started: Instant,
    last: Instant,
}

impl Updates {
    /// Passes each update to `send`, with the seconds first.
    pub fn new(send: impl FnMut(f64, &str) + Send + 'static) -> Self {
        let now = Instant::now();
        Self {
            send: Box::new(send),
            started: now,
            last: now,
        }
    }

    /// Says that the tool is still waiting for `what`, unless the last update was only just sent.
    pub fn waiting(&mut self, what: &str) {
        if self.last.elapsed() >= EVERY {
            self.last = Instant::now();
            (self.send)(self.started.elapsed().as_secs_f64(), what);
        }
    }
}

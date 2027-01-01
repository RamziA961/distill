//! Connects a waiting tool with the agent's program. The tool reports what it is waiting for, and finds
//! out whether the program has cancelled the call.

use std::{
    ops::ControlFlow,
    time::{Duration, Instant},
};

/// How long a tool waits before it says so, and between one update and the next. Most waits are
/// over sooner.
const EVERY: Duration = Duration::from_secs(1);

/// Passes on how many seconds the tool has worked, and what it waits for.
type Tell = dyn FnMut(f64, &str) + Send;

/// The updates of one tool call.
pub struct Updates {
    send: Box<Tell>,
    is_cancelled: Box<dyn Fn() -> bool + Send>,
    started: Instant,
    last: Instant,
}

impl Updates {
    /// Creates updates that are sent with `send`, which gets the seconds since the start and the text.
    /// `is_cancelled` says whether the program has cancelled the call.
    pub fn new(
        send: impl FnMut(f64, &str) + Send + 'static,
        is_cancelled: impl Fn() -> bool + Send + 'static,
    ) -> Self {
        let now = Instant::now();
        Self {
            send: Box::new(send),
            is_cancelled: Box::new(is_cancelled),
            started: now,
            last: now,
        }
    }

    /// Says that the tool is still waiting for `what`, unless the last update was only just sent.
    /// Returns `Break` if the call was cancelled, so that the tool stops waiting.
    pub fn waiting(&mut self, what: &str) -> ControlFlow<()> {
        if self.last.elapsed() >= EVERY {
            self.last = Instant::now();
            (self.send)(self.started.elapsed().as_secs_f64(), what);
        }
        match (self.is_cancelled)() {
            true => ControlFlow::Break(()),
            false => ControlFlow::Continue(()),
        }
    }
}

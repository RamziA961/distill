//! Decides when to look for changes of which to keep a copy, and when to try again.

use std::time::Duration;

use bevy::platform::time::Instant;

/// The longest time between attempts that fail.
const LONGEST_WAIT: Duration = Duration::from_mins(1);

/// When to look for changes next. After a failure, this is later each time, up to [`LONGEST_WAIT`].
pub struct Timing {
    /// How often to look for changes.
    every: Duration,
    looked: Option<Instant>,
    /// Whether the last thing that was started was to keep a copy, as opposed to removing it. If
    /// so, there may be a copy, whether or not it worked.
    keeping: bool,
    /// How many times in a row a copy could not be kept or removed.
    failures: u32,
}

impl Timing {
    pub fn new(every: Duration) -> Self {
        Self {
            every,
            looked: None,
            keeping: false,
            failures: 0,
        }
    }

    /// Changes how often to look for changes.
    #[cfg(test)]
    pub fn set_every(&mut self, every: Duration) {
        self.every = every;
    }

    /// Whether it is time to look, depending on whether something is `unsaved`.
    pub fn is_due(&self, unsaved: bool) -> bool {
        (self.looked).is_none_or(|looked| looked.elapsed() >= self.wait(unsaved))
    }

    /// How long to wait after the last look.
    fn wait(&self, unsaved: bool) -> Duration {
        match (unsaved, self.keeping) {
            // A page may be closed right after saving. If the copy still existed, it would be
            // offered although everything was saved.
            (false, true) => Duration::ZERO,
            (true, false) => self.every,
            // Wait longer after each failure, because each attempt may write a large mesh.
            _ => (self.every)
                .saturating_mul(2_u32.saturating_pow(self.failures))
                .min(self.every.max(LONGEST_WAIT)),
        }
    }

    /// Records that someone is looking for changes now.
    pub fn look(&mut self) {
        self.looked = Some(Instant::now());
    }

    /// Records that a copy is now being kept or removed.
    pub fn start(&mut self, keeping: bool) {
        self.keeping = keeping;
    }

    /// Records that what was started has worked.
    pub fn worked(&mut self) {
        self.failures = 0;
    }

    /// Records that what was started has failed. Returns whether this is new, so that the user
    /// should be told.
    pub fn failed(&mut self) -> bool {
        self.failures += 1;
        self.failures == 1
    }

    /// Whether there is no copy, and none left to remove.
    pub fn is_clear(&self) -> bool {
        !self.keeping && self.failures == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERY: Duration = Duration::from_secs(2);

    #[test]
    fn tries_that_fail_come_further_apart() {
        let mut timing = Timing::new(EVERY);
        timing.start(true);
        let mut waits = Vec::new();
        for _ in 0..7 {
            waits.push(timing.wait(true).as_secs());
            timing.failed();
        }
        assert_eq!(waits, [2, 4, 8, 16, 32, 60, 60]);
        timing.worked();
        assert_eq!(timing.wait(true), EVERY);
    }

    /// Once something has been saved or discarded, its copy is removed right away, however long
    /// the wait for writing it again would have been.
    #[test]
    fn a_copy_no_longer_wanted_does_not_wait() {
        let mut timing = Timing::new(EVERY);
        timing.look();
        timing.start(true);
        timing.failed();
        assert!(!timing.is_due(true));
        assert!(timing.is_due(false));
        // After that, look as often as before, and not sooner for new changes.
        timing.start(false);
        timing.worked();
        assert!(!timing.is_due(false));
        assert_eq!(timing.wait(true), EVERY);
    }
}

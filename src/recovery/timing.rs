//! When to look for changes to keep a copy of, and when to try again.

use std::time::Duration;

use bevy::platform::time::Instant;

/// How long it is at most between tries that fail.
const LONGEST_WAIT: Duration = Duration::from_mins(1);

pub struct Timing {
    /// How often to look for changes.
    every: Duration,
    looked: Option<Instant>,
    /// Whether a copy was last to be kept, not removed: there may be one, whatever came of it.
    keeping: bool,
    /// How many times in a row it could not be kept or removed.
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

    /// Looks for changes this often from now on.
    #[cfg(test)]
    pub fn set_every(&mut self, every: Duration) {
        self.every = every;
    }

    /// Whether to look now, if there is something `unsaved`, or if there is not.
    pub fn is_due(&self, unsaved: bool) -> bool {
        (self.looked).is_none_or(|looked| looked.elapsed() >= self.wait(unsaved))
    }

    /// How long to wait after the last look.
    fn wait(&self, unsaved: bool) -> Duration {
        match (unsaved, self.keeping) {
            // A page may be closed just after saving, and would offer back what was saved.
            (false, true) => Duration::ZERO,
            (true, false) => self.every,
            // Longer after each failure, as each try may write a large mesh.
            _ => (self.every)
                .saturating_mul(2_u32.saturating_pow(self.failures))
                .min(self.every.max(LONGEST_WAIT)),
        }
    }

    /// Changes are looked for now.
    pub fn look(&mut self) {
        self.looked = Some(Instant::now());
    }

    /// A copy is now to be kept, or removed.
    pub fn start(&mut self, keeping: bool) {
        self.keeping = keeping;
    }

    /// What was started worked.
    pub fn worked(&mut self) {
        self.failures = 0;
    }

    /// What was started failed. Gives whether that is new, and so to be told of.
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

    /// However long the wait to write it again, what is saved or discarded is not kept on.
    #[test]
    fn a_copy_no_longer_wanted_does_not_wait() {
        let mut timing = Timing::new(EVERY);
        timing.look();
        timing.start(true);
        timing.failed();
        assert!(!timing.is_due(true));
        assert!(timing.is_due(false));
        // Then as often as ever, and no sooner for new changes.
        timing.start(false);
        timing.worked();
        assert!(!timing.is_due(false));
        assert_eq!(timing.wait(true), EVERY);
    }
}

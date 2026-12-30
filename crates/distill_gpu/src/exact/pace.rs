//! Decides how many points the GPU gets at once.

use std::time::Duration;

/// How long the GPU should work on one submission. The whole desktop waits for each of them.
const TIME: Duration = Duration::from_millis(10);

/// The number of points in the first submission, before it is known how long a point takes. Even a
/// very heavy script gets through these in a fraction of a second.
const FIRST: u32 = 1 << 13;

/// The fewest points in a submission. A submission takes some time however little it does, so
/// smaller ones would only make the work take longer.
const LEAST: u32 = 1 << 8;

/// The pace of one step. Scripts range from light to very heavy, and only the GPU can tell, so each
/// submission is sized by how long the one before it took.
pub(super) struct Pace {
    points: u32,
}

impl Pace {
    pub fn new() -> Self {
        Self { points: FIRST }
    }

    /// The most points that the next submission should have.
    pub fn points(&self) -> u32 {
        self.points
    }

    /// Takes into account that a submission with `points` points took this long.
    pub fn took(&mut self, points: u32, time: Duration) {
        let share = TIME.as_secs_f64() / time.as_secs_f64().max(1e-6);
        let fitting = (f64::from(points) * share) as u32;
        // A smaller submission than was allowed says little about how large one could be.
        if points == self.points || fitting < self.points {
            let limited = fitting.clamp(self.points / 4, self.points.saturating_mul(2));
            self.points = limited.max(LEAST);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs submissions until the pace has settled, on a GPU that takes this long for a point.
    fn settled(per_point: Duration) -> u32 {
        let mut pace = Pace::new();
        for _ in 0..40 {
            pace.took(pace.points(), per_point * pace.points());
        }
        pace.points()
    }

    #[test]
    fn submissions_take_as_long_as_they_should() {
        for per_point in [100, 1_000, 10_000].map(Duration::from_nanos) {
            let time = per_point * settled(per_point);
            let off = time.as_secs_f64() / TIME.as_secs_f64();
            assert!((0.9..1.1).contains(&off), "{per_point:?} gives {time:?}");
        }
        assert_eq!(settled(Duration::from_millis(1)), LEAST);
    }

    /// The last points of a list are few, and say nothing about how many the GPU could take.
    #[test]
    fn a_small_submission_does_not_slow_down_the_next() {
        let mut pace = Pace::new();
        pace.took(3, Duration::from_nanos(3));
        assert_eq!(pace.points(), FIRST);
    }
}

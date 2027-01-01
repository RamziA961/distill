//! Decides how many points the GPU gets at once.
//!
//! The points go to the GPU in batches. Each batch is timed and waited for, and is made of one or
//! more submissions.

use std::{ops::Range, time::Duration};

use web_time::Instant;

use super::runner::Runner;
use crate::PassTimer;

/// How long the GPU should work on one batch. The whole desktop waits for each of them.
const TIME: Duration = Duration::from_millis(10);

/// How long a batch should take if the GPU cannot time it. The time on the clock then includes
/// waiting for whatever else is drawn. With a shorter time to aim for, that would make the batches
/// smaller and smaller.
const CLOCK_TIME: Duration = Duration::from_millis(100);

/// The number of points in the first batch, before it is known how long a point takes. Even a
/// very heavy script gets through these in a fraction of a second.
const FIRST: u32 = 1 << 13;

/// The fewest points in a batch. A batch takes some time however little it does, so smaller ones
/// would only make the work take longer.
const LEAST: u32 = 1 << 8;

/// The most points in a batch. A script can be light at some points and very heavy at the next ones,
/// so a batch can take many times as long as it should.
const MOST: u32 = 1 << 19;

/// The most points in one submission. If a batch takes far too long, it holds up the desktop. If it
/// were a single long submission, the driver would stop the app.
const MOST_SUBMITTED: u32 = 1 << 16;

/// A batch's time is divided by at least this many points. The time that every batch takes
/// would otherwise make the points of a small one look slow.
const LEAST_TIMED: u32 = 1 << 10;

/// The pace of one step. Scripts range from light to very heavy, and only the GPU can tell, so each
/// batch is sized by how long the one before it took.
pub(super) struct Pace {
    points: u32,
}

impl Pace {
    pub fn new() -> Self {
        Self { points: FIRST }
    }

    /// The most points that the next batch should have.
    pub fn points(&self) -> u32 {
        self.points
    }

    /// Takes into account how long a batch with `points` points took.
    pub fn took(&mut self, points: u32, took: Took) {
        let share = took.aim.as_secs_f64() / took.time.as_secs_f64().max(1e-6);
        let fitting = (f64::from(points.max(LEAST_TIMED)) * share) as u32;
        // A smaller batch than was allowed says little about how large one could be.
        if points == self.points || fitting < self.points {
            let limited = fitting.clamp(self.points / 4, self.points.saturating_mul(2));
            self.points = limited.clamp(LEAST, MOST);
        }
    }
}

/// Splits a batch of `count` points into the points of each submission.
pub(super) fn submissions(count: u32) -> impl Iterator<Item = Range<u32>> {
    (0..count)
        .step_by(MOST_SUBMITTED as usize)
        .map(move |first| first..count.min(first + MOST_SUBMITTED))
}

/// How long a batch took, and how long it should have taken.
pub(super) struct Took {
    time: Duration,
    aim: Duration,
}

/// Times one batch: on the GPU if that can write timestamps, and otherwise by the clock.
pub(super) struct Stopwatch {
    /// Give this to whatever submits the end of the batch, so that its timestamps are read.
    pub timer: Option<PassTimer>,
    started: Instant,
}

impl Stopwatch {
    /// Makes a stopwatch, just before the batch is recorded.
    pub fn start(runner: &Runner) -> Self {
        Self {
            timer: PassTimer::new(&runner.device, &runner.queue),
            started: Instant::now(),
        }
    }

    /// Records the start of the batch, before anything else in its first `encoder`.
    pub fn begin(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(timer) = &self.timer {
            timer.begin(encoder);
        }
    }

    /// Records the end of the batch, after all its work in its last `encoder`.
    pub fn end(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(timer) = &self.timer {
            timer.end(encoder);
            timer.resolve(encoder);
        }
    }

    /// How long it took, once the GPU is done. This is `None` if the timestamps cannot be read.
    pub fn took(self) -> Option<Took> {
        let (time, aim) = match self.timer {
            Some(timer) => (timer.took()?.ok()?, TIME),
            None => (self.started.elapsed(), CLOCK_TIME),
        };
        Some(Took { time, aim })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_gpu(time: Duration) -> Took {
        Took { time, aim: TIME }
    }

    /// Runs batches until the pace has settled, on a GPU that takes this long for a point.
    fn settled(per_point: Duration) -> u32 {
        let mut pace = Pace::new();
        for _ in 0..40 {
            pace.took(pace.points(), on_gpu(per_point * pace.points()));
        }
        pace.points()
    }

    #[test]
    fn batches_take_as_long_as_they_should() {
        for per_point in [100, 1_000, 5_000].map(Duration::from_nanos) {
            let time = per_point * settled(per_point);
            let off = time.as_secs_f64() / TIME.as_secs_f64();
            assert!((0.9..1.1).contains(&off), "{per_point:?} gives {time:?}");
        }
    }

    /// However light or heavy a script is, the next points may be very different.
    #[test]
    fn a_batch_is_never_very_large_or_very_small() {
        assert_eq!(settled(Duration::from_nanos(1)), MOST);
        assert_eq!(settled(Duration::from_millis(1)), LEAST);
    }

    #[test]
    fn submissions_cover_the_batch() {
        let parts: Vec<_> = submissions(2 * MOST_SUBMITTED + 3).collect();
        let ends = [0, 1, 2].map(|i| i * MOST_SUBMITTED);
        assert_eq!(
            parts.iter().map(|part| part.start).collect::<Vec<_>>(),
            ends
        );
        assert_eq!(parts[0].end, parts[1].start);
        assert_eq!(parts[2].len(), 3);
    }

    /// The last points of a list are few, and say nothing about how many the GPU could take.
    #[test]
    fn a_small_batch_does_not_slow_down_the_next() {
        let mut pace = Pace::new();
        pace.took(3, on_gpu(Duration::from_micros(20)));
        assert_eq!(pace.points(), FIRST);
    }
}

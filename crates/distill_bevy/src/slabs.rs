//! Splits heavy GPU work into slabs, such as a mesh's bricks or the work of a pipeline's steps.
//! Each slab is a short submission of its own. The slabs are spread over frames, and the size of
//! each depends on how long the one before it took.
//!
//! While the GPU has work queued, nothing else is drawn on the whole desktop, because the work
//! of other programs waits for everything that was submitted before it. What matters is
//! therefore how much is in flight at once, and not only how long each submission is.

use std::{
    collections::VecDeque,
    ops::Range,
    sync::{Arc, OnceLock},
    time::Duration,
};

use bevy::{
    log::debug,
    platform::time::Instant,
    render::{
        render_resource::{CommandEncoder, CommandEncoderDescriptor, WgpuFeatures},
        renderer::{RenderDevice, RenderQueue},
    },
};
use distill_gpu::{BRICK_VOXELS, PassTimer, StepWork};

use crate::{render_jobs::Encoder, steps::StepsWork};

/// How long a slab should keep the GPU busy, as timed on the GPU. With [`SLABS_IN_FLIGHT`] of
/// these slabs, the desktop usually waits about 11 ms for its turn, which fits in a frame at 60
/// Hz. With shorter slabs, the GPU is idle between frames, and then lowers its clock speed: at 6
/// ms, voxelizing the example cow took twice as long as at 10.
const SLAB_TIME: Duration = Duration::from_millis(10);

/// How long a slab should take when it can only be timed by the wall clock. Such times can
/// include waiting for a frame or more. A target of less than a few frames would therefore make
/// the slabs smaller and smaller. This is well below the two seconds that the strictest driver
/// watchdog allows for one job.
const WALL_SLAB_TIME: Duration = Duration::from_millis(100);

/// The number of slabs in flight at once when they are timed on the GPU, each in its own
/// submission. One is running, and one is ready to follow it. With a third, the desktop would
/// miss frames.
const SLABS_IN_FLIGHT: usize = 2;

/// The number of small slabs in flight before any slab has been timed.
const UNTIMED_SLABS_IN_FLIGHT: usize = 2;

/// The number of voxels in a grid's first slab, before any slab has been timed. This takes a
/// fraction of a second, even for a mesh with millions of triangles. At 2 µs per voxel, it would
/// take half a second, and that is many times what the heaviest mesh tried so far has cost.
const FIRST_SLAB_VOXELS: u64 = 1 << 18;

/// The most items of steps' work in one submission, and the size of the first slab, before any
/// has been timed. For a light script, this many items take a small GPU about 40 ms, so a script
/// twenty times heavier stays below a second.
///
/// The size of a slab is guessed from the slab before it. That slab may have had fewer bricks
/// than items, or lighter scripts, so a slab can take many times as long as it should. If it is
/// made of submissions this small, it only holds up the desktop. If it were a single long
/// submission, the driver would stop the app.
const SUBMISSION_ITEMS: u32 = 1 << 13;

/// The number of voxels in the smallest slab. Every slab takes the GPU a few milliseconds,
/// however little it holds. If only its time decided its size, it could shrink to nothing and
/// the work would never finish.
const LEAST_SLAB_VOXELS: u64 = 1 << 15;

/// The most that a slab can grow or shrink compared to the one before, if it is timed by the
/// wall clock. Such times can include waiting for a frame, so this keeps a single odd
/// measurement from having a large effect.
const MOST_SLAB_CHANGE: f64 = 4.0;

/// The most that a slab can grow compared to the one before, if it is timed on the GPU, which
/// measures only the slab itself. This is enough for the second slab of a light mesh to be the
/// rest of its grid. A slab can shrink by any amount.
const MOST_TIMED_SLAB_GROWTH: f64 = 64.0;

/// The longest that a slab may take, if it is timed on the GPU, assuming that each of its items
/// is as slow as those of the slowest slab so far. The number of items is only the most work
/// that there can be, and many may turn out to be empty. A slab of empty items takes no time,
/// but says nothing about the next slab.
const MOST_SLAB_TIME: Duration = Duration::from_millis(100);

/// The number of items that a slab's time is always divided by, at the least, to tell how slow
/// each item is.
///
/// A slab can take 20 ms however little it holds, because it waits behind the drawing of the
/// frame. If that time were divided only by the slab's own items, a small slab would make each
/// item look slow. The slabs after it would be even smaller, and would never grow again. With
/// this minimum, items can seem faster than they are, but a slab is still made of submissions of
/// at most [`SUBMISSION_ITEMS`] items.
const LEAST_STEP_ITEMS_TIMED: u32 = 1 << 10;

/// How a slab's time was measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock {
    /// With timestamps that the GPU wrote at the slab's start and end. This is the time of the
    /// slab alone.
    Gpu,
    /// From when the slab was recorded until the GPU was next seen to have finished it. This can
    /// include waiting for frames. It is used for GPUs without timestamps.
    Wall,
}

/// What is known so far about how long a slab took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reading {
    /// The GPU has not run it yet.
    Pending,
    Took(Duration, Clock),
    /// The slab ran, but its time could not be read. The next slab then has the same size.
    Unknown,
}

/// Reads how long a slab took.
type Timing = Box<dyn Fn() -> Reading + Send + Sync>;

/// Splits a part of the work into slabs. The work consists of a number of items, such as bricks
/// or layers. The size of each slab depends on how long the last one that ran took.
///
/// If slabs are timed on the GPU, several may be in flight, so that the GPU does not have to
/// wait a frame for the next one. If they are timed by the wall clock, only one may be, as their
/// times would overlap.
pub(crate) struct Slabs {
    /// The number of items to record.
    pub(crate) items: u32,
    /// The number of voxels or points that each item samples. This decides the size of the first
    /// slab.
    item_voxels: u64,
    /// The first item that has not been recorded yet.
    next: u32,
    /// The number of items in the next slab.
    size: u32,
    /// The smallest number of items that a slab's time is divided by: see
    /// [`LEAST_STEP_ITEMS_TIMED`].
    least_timed: u32,
    /// The longest time that an item has taken, in seconds, in any of the slabs timed on the
    /// GPU.
    slowest: f64,
    /// The most slabs that may be in flight until one has been timed. After that, this has no
    /// effect.
    most_untimed: usize,
    /// The slabs in flight, oldest first, each with its number of items and its timing.
    in_flight: VecDeque<(u32, Timing)>,
}

impl Slabs {
    pub(crate) fn new(items: u32, item_voxels: u64) -> Self {
        Self::starting_with(items, item_voxels, FIRST_SLAB_VOXELS)
    }

    /// Slabs of which the first holds about `voxels`. This is for work that is known to be
    /// light.
    pub(crate) fn starting_with(items: u32, item_voxels: u64, voxels: u64) -> Self {
        Self {
            items,
            item_voxels,
            next: 0,
            size: (voxels / item_voxels.max(1)).clamp(1, u64::from(u32::MAX)) as u32,
            least_timed: 1,
            slowest: 0.0,
            most_untimed: UNTIMED_SLABS_IN_FLIGHT,
            in_flight: VecDeque::new(),
        }
    }

    /// The next slab. Returns `None` while `most_in_flight` slabs are still on the GPU. Before
    /// any slab has been timed, the limit may be lower.
    fn next(&mut self, most_in_flight: usize) -> Option<Range<u32>> {
        while let Some((bricks, timing)) = self.in_flight.front() {
            match timing() {
                Reading::Pending => break,
                Reading::Took(took, clock) => {
                    let mut size = resized(self.size, *bricks, took, clock);
                    if clock == Clock::Gpu {
                        let shared_among = (*bricks).max(self.least_timed);
                        let each = took.as_secs_f64() / f64::from(shared_among);
                        self.slowest = self.slowest.max(each);
                        size = size.min((MOST_SLAB_TIME.as_secs_f64() / self.slowest) as u32);
                    }
                    self.size = size.max(self.least());
                    self.most_untimed = usize::MAX;
                }
                Reading::Unknown => {}
            }
            self.in_flight.pop_front();
        }
        if self.in_flight.len() >= most_in_flight.min(self.most_untimed) {
            return None;
        }
        let slab = self.next..self.next.saturating_add(self.size).min(self.items);
        self.next = slab.end;
        Some(slab)
    }

    /// Slabs for the items of steps' work, each worth one brick. Scripts can be light or heavy,
    /// so only one slab is in flight until one has been timed.
    pub(crate) fn of_steps(items: u32) -> Self {
        Self {
            most_untimed: 1,
            least_timed: LEAST_STEP_ITEMS_TIMED,
            size: SUBMISSION_ITEMS,
            ..Self::new(items, u64::from(BRICK_VOXELS))
        }
    }

    /// The number of items in the smallest slab: see [`LEAST_SLAB_VOXELS`].
    fn least(&self) -> u32 {
        (LEAST_SLAB_VOXELS / self.item_voxels.max(1)).clamp(1, u64::from(u32::MAX)) as u32
    }

    /// Whether every item has been recorded.
    pub(crate) fn recorded(&self) -> bool {
        self.next >= self.items
    }

    /// The number of voxels or points that `slab` samples.
    pub(crate) fn voxels(&self, slab: &Range<u32>) -> u64 {
        slab.len() as u64 * self.item_voxels
    }

    /// Takes in that `slab` has just been recorded. Once it has run, the time from `timing`
    /// decides the size of the next one.
    fn sent(&mut self, slab: &Range<u32>, timing: Timing) {
        self.in_flight.push_back((slab.len() as u32, timing));
    }
}

/// The size of the next slab, in items, for it to take about as long as it should by this
/// `clock` ([`SLAB_TIME`] or [`WALL_SLAB_TIME`]), if `items` items took `took`. `items` can be
/// less than `size`, for the last slab of the work. The size can change by a factor of at most
/// [`MOST_SLAB_CHANGE`]. If it is timed on the GPU, it can grow by up to
/// [`MOST_TIMED_SLAB_GROWTH`].
fn resized(size: u32, items: u32, took: Duration, clock: Clock) -> u32 {
    let aim = match clock {
        Clock::Gpu => SLAB_TIME,
        Clock::Wall => WALL_SLAB_TIME,
    };
    let wanted = f64::from(items) * aim.as_secs_f64() / took.as_secs_f64().max(1e-6);
    let size = f64::from(size);
    let (least, most) = match clock {
        Clock::Gpu => (1.0, size * MOST_TIMED_SLAB_GROWTH),
        Clock::Wall => (size / MOST_SLAB_CHANGE, size * MOST_SLAB_CHANGE),
    };
    (wanted.clamp(least, most).round() as u32).max(1)
}

/// Reads a slab's time from `timer`, once the slab has run. The frame's encoder, which holds the
/// slab, must have been submitted.
fn gpu_timing(timer: PassTimer, encoder: &mut Encoder) -> Timing {
    let timer = Arc::new(timer);
    let reading = timer.clone();
    encoder.after_submit(move || timer.start_reading());
    Box::new(move || match reading.took() {
        None => Reading::Pending,
        Some(Ok(took)) => Reading::Took(took, Clock::Gpu),
        Some(Err(error)) => {
            debug!("Cannot read a slab's time: {error}");
            Reading::Unknown
        }
    })
}

/// Times a slab from now until the GPU is next seen to have finished the frame's encoder.
fn wall_timing(encoder: &mut Encoder) -> Timing {
    let recorded = Instant::now();
    let done = Arc::new(OnceLock::new());
    let set = done.clone();
    encoder.when_done(move || _ = set.set(Instant::now()));
    Box::new(move || match done.get() {
        None => Reading::Pending,
        Some(at) => Reading::Took(at.saturating_duration_since(recorded), Clock::Wall),
    })
}

/// Splits `items` of steps' work into the items for each submission.
fn submissions(items: Range<u32>) -> impl Iterator<Item = Range<u32>> {
    let end = items.end;
    items
        .step_by(SUBMISSION_ITEMS as usize)
        .map(move |first| first..first.saturating_add(SUBMISSION_ITEMS).min(end))
}

/// Records as much of `work` as `slabs`, which were made for its items, may have in flight.
/// Calls `done` after the last item of each step, as [`StepsWork::record_part`] does. Returns
/// whether all of the work has now been recorded.
pub(crate) fn record_steps(
    slabs: &mut Slabs,
    work: &StepsWork,
    device: &RenderDevice,
    queue: &RenderQueue,
    encoder: &mut Encoder,
    mut done: impl FnMut(&mut CommandEncoder, usize),
) -> bool {
    record_slabs(slabs, device, queue, encoder, |encoder, slab, timer| {
        if let Some(timer) = timer {
            timer.begin(encoder.get());
        }
        for part in submissions(slab) {
            encoder.split();
            work.record_part(device, encoder.get(), part, &mut done);
        }
        if let Some(timer) = timer {
            timer.end(encoder.get());
            timer.resolve(encoder.get());
        }
    })
}

/// Submits `work` to `queue` in parts, none of which keeps a small GPU busy for long. This is
/// for work that something is waiting for, so it is not timed or spread over frames.
pub(crate) fn submit_in_parts(work: &StepWork, device: &RenderDevice, queue: &RenderQueue) {
    for part in submissions(0..work.items()) {
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
        work.record_part(device.wgpu_device(), &mut encoder, part);
        queue.submit([encoder.finish()]);
    }
}

/// Calls `record` for as many of `slabs` as may be in flight. Each slab starts in a submission
/// of its own. All are timed except the last, because whatever reads the result is submitted
/// after it. Returns whether every slab has now been recorded.
pub(crate) fn record_slabs(
    slabs: &mut Slabs,
    device: &RenderDevice,
    queue: &RenderQueue,
    encoder: &mut Encoder,
    mut record: impl FnMut(&mut Encoder, Range<u32>, Option<&PassTimer>),
) -> bool {
    let wgpu_device = device.wgpu_device();
    let timestamps = wgpu_device
        .features()
        .contains(WgpuFeatures::TIMESTAMP_QUERY);
    let most_in_flight = if timestamps { SLABS_IN_FLIGHT } else { 1 };
    while !slabs.recorded() {
        let Some(slab) = slabs.next(most_in_flight) else {
            return false;
        };
        debug!(part = ?slab, voxels = slabs.voxels(&slab), "Recording a slab.");
        let last = slabs.recorded();
        let timer = if last {
            None
        } else {
            PassTimer::new(wgpu_device, queue)
        };
        encoder.split();
        record(encoder, slab.clone(), timer.as_ref());
        if !last {
            let timing = match timer {
                Some(timer) => gpu_timing(timer, encoder),
                None => wall_timing(encoder),
            };
            slabs.sent(&slab, timing);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slabs that are recorded, one after the other, for a GPU that takes `per_voxel` for
    /// each voxel and is timed by the wall clock.
    fn slabs(bricks: u32, per_voxel: Duration) -> Vec<Range<u32>> {
        timed_slabs(bricks, per_voxel, Clock::Wall)
    }

    fn timed_slabs(bricks: u32, per_voxel: Duration, clock: Clock) -> Vec<Range<u32>> {
        let mut slabs = Slabs::new(bricks, u64::from(BRICK_VOXELS));
        let mut recorded = Vec::new();
        while !slabs.recorded() {
            let slab = slabs.next(1).expect("the slab before is done");
            let took = per_voxel * slabs.voxels(&slab) as u32;
            slabs.sent(&slab, Box::new(move || Reading::Took(took, clock)));
            recorded.push(slab);
        }
        recorded
    }

    #[test]
    fn slabs_cover_every_brick_once_in_order() {
        for (bricks, per_voxel) in [
            (100_000, Duration::from_nanos(1)),
            (100_000, Duration::from_micros(2)),
            (7, Duration::from_micros(2)),
        ] {
            let slabs = slabs(bricks, per_voxel);
            assert_eq!(slabs.first().unwrap().start, 0);
            assert_eq!(slabs.last().unwrap().end, bricks);
            assert!(slabs.windows(2).all(|pair| pair[0].end == pair[1].start));
            assert!(slabs.iter().all(|slab| !slab.is_empty()));
        }
        assert!(Slabs::new(0, 1).recorded());
    }

    #[test]
    fn a_slab_waits_for_the_one_before() {
        let mut slabs = Slabs::new(100_000, u64::from(BRICK_VOXELS));
        let first = slabs.next(1).unwrap();
        let done = Arc::new(OnceLock::new());
        let read = done.clone();
        slabs.sent(
            &first,
            Box::new(move || *read.get().unwrap_or(&Reading::Pending)),
        );
        assert_eq!(slabs.next(1), None, "a slab is still on the GPU");
        _ = done.set(Reading::Unknown);
        let second = slabs.next(1).unwrap();
        assert_eq!(second.start, first.end);
        assert_eq!(second.len(), first.len(), "unknown keeps the size");
    }

    #[test]
    fn slabs_grow_on_a_fast_gpu_and_shrink_on_a_slow_one() {
        // At 2 µs per voxel, a brick takes about 1.5 ms. The slabs settle at about 69 bricks,
        // each slab taking about `WALL_SLAB_TIME`.
        let per_voxel = Duration::from_micros(2);
        let slow = slabs(100_000, per_voxel);
        let took = |slab: &Range<u32>| per_voxel * slab.len() as u32 * BRICK_VOXELS;
        // The first slab, before any has been timed, takes as long as `FIRST_SLAB_VOXELS` do.
        assert!(took(&slow[0]) < Duration::from_secs(1));
        let sizes: Vec<_> = slow.iter().map(|slab| slab.len()).collect();
        assert!(
            slow[3..slow.len() - 1]
                .iter()
                .all(|slab| (60..=75).contains(&slab.len())),
            "{sizes:?}"
        );
        let longest = slow[1..].iter().map(took).max().unwrap();
        assert!(longest <= WALL_SLAB_TIME * 2, "a slab took {longest:?}");
        // At 1 ns per voxel, 100 ms is enough for 100 million voxels, so the slabs grow by a
        // factor of four each time.
        let fast = slabs(1_000_000, Duration::from_nanos(1));
        let sizes: Vec<_> = fast.iter().map(|slab| slab.len()).collect();
        assert_eq!(&sizes[..3], &[359, 1436, 5744], "{sizes:?}");
    }

    #[test]
    fn a_slab_changes_size_by_at_most_fourfold() {
        assert_eq!(resized(10, 10, WALL_SLAB_TIME, Clock::Wall), 10);
        assert_eq!(resized(10, 10, WALL_SLAB_TIME / 2, Clock::Wall), 20);
        assert_eq!(resized(10, 10, Duration::ZERO, Clock::Wall), 40);
        assert_eq!(resized(10, 10, WALL_SLAB_TIME * 100, Clock::Wall), 3);
        assert_eq!(resized(1, 1, WALL_SLAB_TIME * 100, Clock::Wall), 1);
    }

    /// If two slabs may be in flight, the second is given out while the first is running. The
    /// third is only given out once the first is done, and its size depends on the first one's
    /// time.
    #[test]
    fn two_slabs_may_be_in_flight() {
        let mut slabs = Slabs::new(100_000, u64::from(BRICK_VOXELS));
        let pending = || -> Timing { Box::new(|| Reading::Pending) };
        let first = slabs.next(2).unwrap();
        let done = Arc::new(OnceLock::new());
        let read = done.clone();
        slabs.sent(
            &first,
            Box::new(move || *read.get().unwrap_or(&Reading::Pending)),
        );
        let second = slabs.next(2).expect("one is in flight");
        assert_eq!(second.start, first.end);
        slabs.sent(&second, pending());
        assert_eq!(slabs.next(2), None, "two are in flight");
        _ = done.set(Reading::Took(SLAB_TIME / 2, Clock::Gpu));
        let third = slabs.next(2).expect("the first is done");
        assert_eq!(third.len(), 2 * first.len());
    }

    /// If slabs are timed on the GPU, they grow by a factor of sixty-four at most, and shrink
    /// straight to the right size.
    #[test]
    fn a_slab_timed_on_the_gpu_goes_straight_to_its_size() {
        assert_eq!(resized(10, 10, SLAB_TIME / 1000, Clock::Gpu), 640);
        assert_eq!(resized(10, 10, SLAB_TIME / 20, Clock::Gpu), 200);
        assert_eq!(resized(100, 100, SLAB_TIME * 50, Clock::Gpu), 2);
    }

    /// A light mesh that is timed on the GPU takes few slabs: a small one first, and then slabs
    /// of the right length.
    #[test]
    fn a_light_mesh_timed_on_the_gpu_takes_few_slabs() {
        let gpu = timed_slabs(20_000, Duration::from_nanos(2), Clock::Gpu);
        // This is 29 ms of work.
        assert_eq!(gpu.len(), 4, "{gpu:?}");
        let wall = timed_slabs(20_000, Duration::from_nanos(2), Clock::Wall);
        assert!(wall.len() > 2, "{wall:?}");
    }

    /// If some slabs had almost nothing in them, the next one is still no larger than it may be
    /// if its items are as slow as in the slowest slab.
    #[test]
    fn slabs_with_nothing_in_them_do_not_make_the_next_too_large() {
        let mut slabs = Slabs::of_steps(u32::MAX);
        let mut next = |took: Duration| {
            let slab = slabs.next(1).unwrap();
            slabs.sent(&slab, Box::new(move || Reading::Took(took, Clock::Gpu)));
            slab.len() as u32
        };
        // A small GPU. At first every item has bricks, and then none do.
        let each = Duration::from_micros(5);
        let first = next(each * SUBMISSION_ITEMS);
        assert_eq!(first, SUBMISSION_ITEMS);
        for _ in 0..4 {
            let items = next(Duration::from_micros(1));
            assert!(each * items <= MOST_SLAB_TIME, "{items} items");
        }
    }

    /// If small slabs had to wait behind other work, this does not hold back the slabs after
    /// them, which have almost nothing in them.
    #[test]
    fn slabs_grow_again_after_small_ones_that_waited() {
        let mut slabs = Slabs::of_steps(u32::MAX);
        let mut next = |took: Duration| {
            let slab = slabs.next(1).unwrap();
            slabs.sent(&slab, Box::new(move || Reading::Took(took, Clock::Gpu)));
            slab.len() as u32
        };
        next(Duration::from_millis(200));
        for _ in 0..20 {
            next(SLAB_TIME * 2);
        }
        for _ in 0..4 {
            next(Duration::from_micros(24));
        }
        let items = next(Duration::from_micros(24));
        assert!(items >= 4000, "{items} items");
    }

    /// The last slab of the bricks can be shorter than the size asked for. Its time counts for
    /// the bricks that it really held.
    #[test]
    fn a_short_slab_is_timed_by_the_bricks_it_held() {
        assert_eq!(resized(100, 20, WALL_SLAB_TIME / 5, Clock::Wall), 100);
        assert_eq!(resized(100, 20, WALL_SLAB_TIME, Clock::Wall), 25);
    }

    /// A GPU for which every slab takes long, however little it holds, still finishes the work.
    #[test]
    fn slabs_never_shrink_to_nothing() {
        let mut slabs = Slabs::new(10_000, u64::from(BRICK_VOXELS));
        let mut count = 0;
        while let Some(slab) = slabs.next(1).filter(|slab| !slab.is_empty()) {
            slabs.sent(&slab, Box::new(|| Reading::Took(SLAB_TIME * 3, Clock::Gpu)));
            count += 1;
        }
        assert!(count < 250, "{count} slabs");
    }

    /// Steps go one slab at a time until one has been timed. After that, a slab holds as many
    /// items as fit the time.
    #[test]
    fn steps_wait_until_a_slab_is_timed() {
        let mut slabs = Slabs::of_steps(1_000_000);
        let first = slabs.next(2).unwrap();
        assert_eq!(first, 0..8192);
        let done = Arc::new(OnceLock::new());
        let read = done.clone();
        slabs.sent(
            &first,
            Box::new(move || *read.get().unwrap_or(&Reading::Pending)),
        );
        assert_eq!(slabs.next(2), None, "the first is not timed");
        _ = done.set(Reading::Took(SLAB_TIME / 4, Clock::Gpu));
        assert_eq!(slabs.next(2), Some(8192..5 * 8192));
    }
}

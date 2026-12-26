//! Heavy GPU work split into slabs, each a short submission of its own spread over frames
//! and sized from how long the one before took: a mesh's bricks, or the work of a pipeline's
//! steps.
//!
//! While work is queued on the GPU nothing else is drawn, on the whole desktop: other
//! programs' work waits behind everything submitted before it. So what matters is how much
//! is in flight at once, not only how long each submission is.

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

/// How long a slab should keep the GPU, timed on it. With [`SLABS_IN_FLIGHT`] of them, the
/// desktop mostly waits about 11 ms for its turn, inside a 60 Hz frame. Shorter ones leave
/// the GPU idle between frames, and it then slows its clocks: at 6 ms the example cow took
/// twice as long to voxelize as at 10.
const SLAB_TIME: Duration = Duration::from_millis(10);

/// How long a slab should take by the wall clock, whose times can include waiting for a
/// frame or more, so that aiming at less than a few would shrink slabs for ever: well inside
/// the two seconds the strictest driver watchdog allows one job.
const WALL_SLAB_TIME: Duration = Duration::from_millis(100);

/// Slabs in flight at once when timed on the GPU, each a submission of its own: one running
/// and one to follow it. A third makes the desktop miss frames.
const SLABS_IN_FLIGHT: usize = 2;

/// Small slabs in flight before any has been timed.
const UNTIMED_SLABS_IN_FLIGHT: usize = 2;

/// Voxels in a grid's first slab, before any slab has been timed: a fraction of a second
/// even for a mesh of millions of triangles, and half of one at 2 µs a voxel, many times
/// what the heaviest mesh tried has cost.
const FIRST_SLAB_VOXELS: u64 = 1 << 18;

/// Items of steps' work in one submission, at most, and in the first slab, before any has
/// been timed. A slab's size is guessed from the one before, whose bricks may have been
/// fewer than its items or its scripts lighter, so a slab can take many times what it
/// should: made of submissions this small it only holds up the desktop, where one long
/// submission would have the driver stop the app. A light script's take a small GPU about
/// 40 ms, so one twenty times heavier stays inside a second.
const SUBMISSION_ITEMS: u32 = 1 << 13;

/// Voxels in the smallest slab: a slab takes the GPU a few milliseconds however little it
/// holds, so one sized by its time alone could shrink to nothing and never finish.
const LEAST_SLAB_VOXELS: u64 = 1 << 15;

/// The most a slab grows or shrinks from the one before when timed by the wall clock, whose
/// times can include waiting for a frame, so one odd timing cannot swing it.
const MOST_SLAB_CHANGE: f64 = 4.0;

/// The most a slab grows from the one before when timed on the GPU, which times it alone:
/// enough that a light mesh's second slab is the rest of its grid. It may shrink any amount.
const MOST_TIMED_SLAB_GROWTH: f64 = 64.0;

/// The longest a slab may take when timed on the GPU, were each of its items as slow as the
/// slowest slab's so far. Items are the most work there can be, and many can turn out to be
/// none: a slab of those takes no time, and says nothing of the next.
const MOST_SLAB_TIME: Duration = Duration::from_millis(100);

/// The fewest items of steps' work a slab's time is shared among to tell how slow each is. A
/// slab can take 20 ms however little it holds, waiting behind the frame's drawing: shared
/// among only its own items, that made each look slower the fewer there were, and the slabs
/// after it smaller still, never to grow again. Items can so be taken for faster than they
/// are, but a slab of them is still made of submissions of [`SUBMISSION_ITEMS`] at most.
const LEAST_STEP_ITEMS_TIMED: u32 = 1 << 10;

/// What a slab's time was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock {
    /// Timestamps the GPU wrote as the slab began and ended: its time alone.
    Gpu,
    /// From recording the slab until the GPU was next seen to be done with it, which can
    /// include waiting for frames. For GPUs without timestamps.
    Wall,
}

/// What is known so far of how long a slab took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reading {
    /// The GPU has not run it yet.
    Pending,
    Took(Duration, Clock),
    /// It ran, but its time could not be read: the next slab is the same size.
    Unknown,
}

/// Reads how long a slab took.
type Timing = Box<dyn Fn() -> Reading + Send + Sync>;

/// Splits a part of the work, a run of items such as bricks or layers, into slabs, each
/// sized from how long the last one run took. Timed on the GPU, several may be in flight, so
/// the GPU need not wait a frame for the next; timed on the wall clock, whose times would
/// then overlap, one.
pub(crate) struct Slabs {
    /// The items to record.
    pub(crate) items: u32,
    /// Voxels or points each item samples, which sizes the first slab.
    item_voxels: u64,
    /// The first item not yet recorded.
    next: u32,
    /// Items the next slab holds.
    size: u32,
    /// The fewest items a slab's time is shared among: see [`LEAST_STEP_ITEMS_TIMED`].
    least_timed: u32,
    /// The most seconds an item has taken, over the slabs timed on the GPU.
    slowest: f64,
    /// The most slabs in flight until one has been timed, then no limit of its own.
    most_untimed: usize,
    /// The slabs in flight, oldest first: their items, and how long each took.
    in_flight: VecDeque<(u32, Timing)>,
}

impl Slabs {
    pub(crate) fn new(items: u32, item_voxels: u64) -> Self {
        Self::starting_with(items, item_voxels, FIRST_SLAB_VOXELS)
    }

    /// Slabs the first of which holds about `voxels`, for work known to be light.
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

    /// The next slab, or `None` while `most_in_flight` are still on the GPU, or fewer before
    /// any has been timed.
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

    /// Items of steps' work, each a brick's worth: scripts can be light or heavy, so one slab
    /// is in flight until one has been timed.
    pub(crate) fn of_steps(items: u32) -> Self {
        Self {
            most_untimed: 1,
            least_timed: LEAST_STEP_ITEMS_TIMED,
            size: SUBMISSION_ITEMS,
            ..Self::new(items, u64::from(BRICK_VOXELS))
        }
    }

    /// Items in the smallest slab: see [`LEAST_SLAB_VOXELS`].
    fn least(&self) -> u32 {
        (LEAST_SLAB_VOXELS / self.item_voxels.max(1)).clamp(1, u64::from(u32::MAX)) as u32
    }

    /// Whether every item has been recorded.
    pub(crate) fn recorded(&self) -> bool {
        self.next >= self.items
    }

    /// Voxels or points `slab` samples.
    pub(crate) fn voxels(&self, slab: &Range<u32>) -> u64 {
        slab.len() as u64 * self.item_voxels
    }

    /// Waits for `slab`, just recorded, to be run, then sizes the next from what `timing`
    /// reads.
    fn sent(&mut self, slab: &Range<u32>, timing: Timing) {
        self.in_flight.push_back((slab.len() as u32, timing));
    }
}

/// The size, in items, for the next slab to take about as long as it should by `clock`
/// ([`SLAB_TIME`] or [`WALL_SLAB_TIME`]), given that `items` took `took`: fewer than `size`
/// when the slab ended the work. It changes `size` by at most [`MOST_SLAB_CHANGE`], or grows
/// it by [`MOST_TIMED_SLAB_GROWTH`] when timed on the GPU.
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

/// Reads `slab`'s time from `timer` once it has run, after the frame's encoder holding it
/// is submitted.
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

/// Times a slab from now until the GPU is next seen to have run the frame's encoder.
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

/// `items` of steps' work, as those of each submission that holds them.
fn submissions(items: Range<u32>) -> impl Iterator<Item = Range<u32>> {
    let end = items.end;
    items
        .step_by(SUBMISSION_ITEMS as usize)
        .map(move |first| first..first.saturating_add(SUBMISSION_ITEMS).min(end))
}

/// Records as much of `work` as `slabs`, made for its items, may have in flight, calling
/// `done` after the last item of each step's as [`StepsWork::record_part`] does. Returns
/// whether all of it has now been recorded.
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

/// Submits `work` to `queue` in parts none of which keeps a small GPU busy for long, for work
/// something waits for: nothing is timed, or spread over frames.
pub(crate) fn submit_in_parts(work: &StepWork, device: &RenderDevice, queue: &RenderQueue) {
    for part in submissions(0..work.items()) {
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
        work.record_part(device.wgpu_device(), &mut encoder, part);
        queue.submit([encoder.finish()]);
    }
}

/// Records as many of `slabs` with `record` as may be in flight, each begun in a submission
/// of its own, timed unless it is the last, as what reads the work is submitted after it. Returns
/// whether every slab has now been recorded.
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

    /// Slabs, recorded as the GPU finishes each, from a GPU taking `per_voxel` a voxel,
    /// timed on the wall clock.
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
        // At 2 µs a voxel a brick takes about 1.5 ms: slabs settle at about 69 bricks, each
        // taking about `WALL_SLAB_TIME`.
        let per_voxel = Duration::from_micros(2);
        let slow = slabs(100_000, per_voxel);
        let took = |slab: &Range<u32>| per_voxel * slab.len() as u32 * BRICK_VOXELS;
        // The first, before any is timed, takes what `FIRST_SLAB_VOXELS` does.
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
        // At 1 ns a voxel, 100 ms is 100 million voxels: the slabs grow fourfold a time.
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

    /// With two allowed in flight, a second slab is handed out while the first runs, and
    /// a third only once the first is done, sized from its time.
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

    /// Timed on the GPU, a slab grows sixty-four-fold at most, and shrinks straight to size.
    #[test]
    fn a_slab_timed_on_the_gpu_goes_straight_to_its_size() {
        assert_eq!(resized(10, 10, SLAB_TIME / 1000, Clock::Gpu), 640);
        assert_eq!(resized(10, 10, SLAB_TIME / 20, Clock::Gpu), 200);
        assert_eq!(resized(100, 100, SLAB_TIME * 50, Clock::Gpu), 2);
    }

    /// A light mesh timed on the GPU takes few slabs: a first small one, then ones of its time.
    #[test]
    fn a_light_mesh_timed_on_the_gpu_takes_few_slabs() {
        let gpu = timed_slabs(20_000, Duration::from_nanos(2), Clock::Gpu);
        // 29 ms of work.
        assert_eq!(gpu.len(), 4, "{gpu:?}");
        let wall = timed_slabs(20_000, Duration::from_nanos(2), Clock::Wall);
        assert!(wall.len() > 2, "{wall:?}");
    }

    /// After slabs with next to nothing in them, one is no larger than it may be with as much
    /// in it as the slowest had.
    #[test]
    fn slabs_with_nothing_in_them_do_not_make_the_next_too_large() {
        let mut slabs = Slabs::of_steps(u32::MAX);
        let mut next = |took: Duration| {
            let slab = slabs.next(1).unwrap();
            slabs.sent(&slab, Box::new(move || Reading::Took(took, Clock::Gpu)));
            slab.len() as u32
        };
        // A small GPU, with bricks in every item, then in none.
        let each = Duration::from_micros(5);
        let first = next(each * SUBMISSION_ITEMS);
        assert_eq!(first, SUBMISSION_ITEMS);
        for _ in 0..4 {
            let items = next(Duration::from_micros(1));
            assert!(each * items <= MOST_SLAB_TIME, "{items} items");
        }
    }

    /// Small slabs that waited behind other work do not hold back the ones after them, which
    /// have next to nothing in them.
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

    /// The short slab ending the bricks is timed by the bricks it held, not the size asked
    /// for.
    #[test]
    fn a_short_slab_is_timed_by_the_bricks_it_held() {
        assert_eq!(resized(100, 20, WALL_SLAB_TIME / 5, Clock::Wall), 100);
        assert_eq!(resized(100, 20, WALL_SLAB_TIME, Clock::Wall), 25);
    }

    /// A GPU that takes long however little a slab holds still gets through the work.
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

    /// Steps go one slab at a time until one is timed, then as many items as their time
    /// allows.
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

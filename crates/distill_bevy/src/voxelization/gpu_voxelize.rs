//! Voxelizes meshes with distill_gpu inside Bevy's render world, into a texture of their
//! own that script steps then read. Nothing here comes back to the CPU.
//!
//! The mesh is sampled sparsely: once per cell of the grid, then finely only in the cells
//! near its surface, its bricks, which the GPU counts first. A heavy mesh on a fine grid
//! can still take the GPU seconds, longer than drivers let one job run before they reset
//! the GPU, so its bricks are sampled a slab a frame, each sized from how long the one
//! before took. The bricks and the coarse grid are then written out dense.

use std::{
    collections::VecDeque,
    ops::Range,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use bevy::{
    ecs::system::{
        SystemParamItem,
        lifetimeless::{Read, SRes},
    },
    prelude::*,
    render::{
        RenderApp,
        render_asset::RenderAssets,
        render_resource::{TextureUsages, WgpuFeatures},
        renderer::{RenderAdapter, RenderDevice, RenderQueue},
        texture::GpuImage,
    },
};
use distill_core::{BRICK, Bvh, SdfGrid};
use distill_gpu::{BRICK_VOXELS, BrickCount, PassTimer, Voxelization, Voxelizer, check_sdf_format};

use crate::{
    bvh::BvhData,
    render_jobs::{Encoder, JobsDone, RenderJob, add_render_jobs},
    sdf::sdf_image,
    voxelization::{GridRoom, Sides, VoxelResolution, VoxelizationSystems, VoxelizeTargetMarker},
};

/// Voxels between the room left around the mesh and the grid's faces, along the longest
/// axis, so a surface at the edge of that room stays inside the grid.
pub(crate) const EDGE_MARGIN: u32 = 4;

/// An entity's mesh, voxelized: the grid it covers, in the mesh's space, and the image
/// holding the field. Script steps read it to write the entity's [`crate::SdfData`].
#[derive(Component, Debug)]
pub struct VoxelizedSdf {
    pub grid: SdfGrid,
    /// The room left around the mesh's bounds, which the grid was fitted to.
    pub(crate) room: Sides,
    pub(crate) image: Handle<Image>,
    /// Whether the image has been submitted to the GPU.
    voxelized: bool,
}

impl VoxelizedSdf {
    pub fn is_voxelized(&self) -> bool {
        self.voxelized
    }
}

/// Marks an entity whose SDF has been requested but not yet written.
#[derive(Component)]
struct AwaitingSdf;

#[derive(Resource)]
struct GpuVoxelizer(Voxelizer);

/// Present in the main world when the voxelizer could not be built.
#[derive(Resource)]
struct VoxelizerUnavailable;

/// Voxelizing an entity's mesh into its [`VoxelizedSdf`]'s image, while it awaits it.
struct Voxelize;

struct Job {
    bvh: Bvh,
    grid: SdfGrid,
    image: AssetId<Image>,
    stage: Stage,
}

/// How far a [`Job`] has got.
enum Stage {
    /// Waiting for the image to reach the GPU.
    Start,
    /// The cells recorded, waiting for the GPU to say how many bricks they took.
    Counting(Voxelization, BrickCount),
    /// The bricks given a pool, and those recorded so far.
    Bricks(Voxelization, Slabs),
}

/// How long a slab should keep the GPU: well inside the two seconds the strictest driver
/// watchdog allows one job, and short enough that frames keep coming meanwhile.
const SLAB_TIME: Duration = Duration::from_millis(100);

/// Voxels in a grid's first slab, before any slab has been timed: a fraction of a second
/// even for a mesh of millions of triangles, and half of one at 2 µs a voxel, many times
/// what the heaviest mesh tried has cost.
const FIRST_SLAB_VOXELS: u64 = 1 << 18;

/// The most a slab grows or shrinks from the one before when timed by the wall clock, whose
/// times can include waiting for a frame, so one odd timing cannot swing it.
const MOST_SLAB_CHANGE: f64 = 4.0;

/// The most a slab grows from the one before when timed on the GPU, which times it alone:
/// enough that a light mesh's second slab is the rest of its grid. It may shrink any amount.
const MOST_TIMED_SLAB_GROWTH: f64 = 64.0;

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

/// Splits a grid's bricks into slabs, each sized from how long the last one run took.
/// Timed on the GPU, two may be in flight, so the GPU need not wait a frame for the next;
/// timed on the wall clock, whose times would then overlap, one.
struct Slabs {
    /// The bricks to sample.
    bricks: u32,
    /// The first brick not yet recorded.
    next: u32,
    /// Bricks the next slab holds.
    size: u32,
    /// The slabs in flight, oldest first: their bricks, and how long each took.
    in_flight: VecDeque<(u32, Timing)>,
}

impl Slabs {
    fn new(bricks: u32) -> Self {
        Self {
            bricks,
            next: 0,
            size: (FIRST_SLAB_VOXELS / u64::from(BRICK_VOXELS)).clamp(1, u64::from(u32::MAX))
                as u32,
            in_flight: VecDeque::new(),
        }
    }

    /// The next slab, or `None` while `most_in_flight` are still on the GPU.
    fn next(&mut self, most_in_flight: usize) -> Option<Range<u32>> {
        while let Some((bricks, timing)) = self.in_flight.front() {
            match timing() {
                Reading::Pending => break,
                Reading::Took(took, clock) => {
                    self.size = resized(self.size, *bricks, took, clock);
                }
                Reading::Unknown => {}
            }
            self.in_flight.pop_front();
        }
        if self.in_flight.len() >= most_in_flight {
            return None;
        }
        let slab = self.next..self.next.saturating_add(self.size).min(self.bricks);
        self.next = slab.end;
        Some(slab)
    }

    /// Whether every brick has been recorded.
    fn recorded(&self) -> bool {
        self.next >= self.bricks
    }

    /// Waits for `slab`, just recorded, to be run, then sizes the next from what `timing`
    /// reads.
    fn sent(&mut self, slab: &Range<u32>, timing: Timing) {
        self.in_flight.push_back((slab.len() as u32, timing));
    }
}

/// Voxels sampled for `slab`'s bricks.
fn voxels(slab: &Range<u32>) -> u64 {
    slab.len() as u64 * u64::from(BRICK_VOXELS)
}

/// The size, in bricks, for the next slab to take about [`SLAB_TIME`], given that `bricks`
/// took `took` by `clock`: fewer than `size` when the slab ended the grid's bricks. It
/// changes `size` by at most [`MOST_SLAB_CHANGE`], or grows it by
/// [`MOST_TIMED_SLAB_GROWTH`] when timed on the GPU.
fn resized(size: u32, bricks: u32, took: Duration, clock: Clock) -> u32 {
    let wanted = f64::from(bricks) * SLAB_TIME.as_secs_f64() / took.as_secs_f64().max(1e-6);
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

impl RenderJob for Voxelize {
    type Request = (Read<BvhData>, Read<VoxelizedSdf>);
    type Filter = With<AwaitingSdf>;
    /// Each image is voxelized once: a new grid comes with a new image.
    type Key = AssetId<Image>;
    type Job = Job;
    /// The image voxelized, which may since have been replaced by one on another grid.
    type Done = AssetId<Image>;
    type Param = (
        Option<SRes<GpuVoxelizer>>,
        SRes<RenderAssets<GpuImage>>,
        SRes<RenderQueue>,
    );

    const LABEL: &'static str = "distill voxelize";

    fn key((_, data): &(&BvhData, &VoxelizedSdf)) -> AssetId<Image> {
        data.image.id()
    }

    fn job((BvhData(bvh), data): (&BvhData, &VoxelizedSdf)) -> Job {
        Job {
            bvh: bvh.clone(),
            grid: data.grid,
            image: data.image.id(),
            stage: Stage::Start,
        }
    }

    fn record(
        job: &mut Job,
        (voxelizer, images, queue): &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<AssetId<Image>> {
        // Without a voxelizer the main world never asks; see `queue_voxelization`.
        let voxelizer = &voxelizer.as_ref()?.0;
        let wgpu_device = device.wgpu_device();
        match std::mem::replace(&mut job.stage, Stage::Start) {
            Stage::Start => {
                let image = images.get(job.image)?;
                let voxelization =
                    voxelizer.prepare(wgpu_device, &job.bvh, &job.grid, &image.texture_view);
                let count = voxelizer.record_cells(encoder.get(), &voxelization);
                let start = count.clone();
                encoder.after_submit(move || start.start());
                job.stage = Stage::Counting(voxelization, count);
                None
            }
            Stage::Counting(mut voxelization, count) => match count.poll(wgpu_device) {
                None => {
                    job.stage = Stage::Counting(voxelization, count);
                    None
                }
                Some(Err(error)) => {
                    // Start again.
                    warn!("Cannot read back how many bricks the mesh takes: {error}");
                    None
                }
                Some(Ok(bricks)) => {
                    let cells = ((job.grid.resolution + BRICK - 1) / BRICK).element_product();
                    info!(
                        bricks,
                        cells, "Sampling the mesh finely in {bricks} of {cells} cells."
                    );
                    if let Err(error) = voxelizer.give_pool(wgpu_device, &mut voxelization, bricks)
                    {
                        error!("Cannot voxelize the mesh on this grid: {error}");
                        return Some(job.image);
                    }
                    job.stage = Stage::Bricks(voxelization, Slabs::new(bricks));
                    Self::record_bricks(job, voxelizer, device, queue, encoder)
                }
            },
            stage @ Stage::Bricks(..) => {
                job.stage = stage;
                Self::record_bricks(job, voxelizer, device, queue, encoder)
            }
        }
    }
}

impl Voxelize {
    /// Records the next slab of `job`'s bricks, if the GPU is ready for it, and writes out
    /// the field once every brick is recorded.
    fn record_bricks(
        job: &mut Job,
        voxelizer: &Voxelizer,
        device: &RenderDevice,
        queue: &RenderQueue,
        encoder: &mut Encoder,
    ) -> Option<AssetId<Image>> {
        let Stage::Bricks(voxelization, slabs) = &mut job.stage else {
            unreachable!("called once the bricks have a pool");
        };
        let wgpu_device = device.wgpu_device();
        if !slabs.recorded() {
            let timestamps = wgpu_device
                .features()
                .contains(WgpuFeatures::TIMESTAMP_QUERY);
            let slab = slabs.next(if timestamps { 2 } else { 1 })?;
            debug!(bricks = ?slab, voxels = voxels(&slab), "Sampling a slab of bricks.");
            // What reads the image is submitted after it, so the last slab needs no timing.
            let last = slabs.recorded();
            let timer = if last {
                None
            } else {
                PassTimer::new(wgpu_device, queue)
            };
            voxelizer.record_bricks(
                wgpu_device,
                encoder.get(),
                voxelization,
                slab.clone(),
                timer.as_ref(),
            );
            if !last {
                let timing = match timer {
                    Some(timer) => gpu_timing(timer, encoder),
                    None => wall_timing(encoder),
                };
                slabs.sent(&slab, timing);
                return None;
            }
        }
        voxelizer.record_densify(wgpu_device, encoder.get(), voxelization);
        Some(job.image)
    }
}

pub struct GpuVoxelizePlugin;

impl Plugin for GpuVoxelizePlugin {
    fn build(&self, app: &mut App) {
        add_render_jobs::<Voxelize>(app);
        app.add_systems(
            Update,
            (queue_voxelization, receive_voxelized).in_set(VoxelizationSystems),
        );
    }

    fn finish(&self, app: &mut App) {
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            app.insert_resource(VoxelizerUnavailable);
            return;
        };
        let device = render_app.world().resource::<RenderDevice>();
        let adapter = render_app.world().resource::<RenderAdapter>();
        if let Err(error) = check_sdf_format(adapter, device.wgpu_device()) {
            error!("Cannot hold SDFs on this GPU; no mesh will be voxelized: {error}");
            app.insert_resource(VoxelizerUnavailable);
            return;
        }
        match Voxelizer::new(device.wgpu_device()) {
            Ok(voxelizer) => {
                render_app.insert_resource(GpuVoxelizer(voxelizer));
            }
            Err(error) => {
                error!("Cannot build the voxelizer; no mesh will be voxelized: {error}");
                app.insert_resource(VoxelizerUnavailable);
            }
        }
    }
}

/// Gives each mesh with a BVH a grid and an empty SDF image for the render world to fill.
/// The grid is fitted to the mesh's bounds and the [`GridRoom`] around them, once that is
/// known; without one, to the bounds alone.
#[allow(clippy::type_complexity)]
fn queue_voxelization(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    meshes: Query<
        (Entity, &BvhData, Option<&GridRoom>),
        (With<VoxelizeTargetMarker>, Without<VoxelizedSdf>),
    >,
    unavailable: Option<Res<VoxelizerUnavailable>>,
    resolution: Res<VoxelResolution>,
) {
    let VoxelResolution(resolution) = *resolution;
    for (entity, BvhData(bvh), room) in meshes.iter() {
        let room = match room {
            None => Sides::ZERO,
            Some(room) => match room.applied() {
                Some(room) => room,
                None => continue,
            },
        };
        if unavailable.is_some() {
            warn!("Cannot voxelize entity {entity:?}: the voxelizer is unavailable.");
            commands.entity(entity).remove::<VoxelizeTargetMarker>();
            continue;
        }

        let grid = match SdfGrid::fit(&room.around(&bvh.bounds()), resolution, EDGE_MARGIN) {
            Ok(grid) => grid,
            Err(error) => {
                error!("Cannot voxelize entity {entity:?}: {error}");
                commands.entity(entity).remove::<VoxelizeTargetMarker>();
                continue;
            }
        };

        info!(
            triangles = bvh.triangles().len(),
            resolution = %grid.resolution,
            "Voxelizing entity {entity:?}."
        );
        commands.entity(entity).insert((
            VoxelizedSdf {
                grid,
                room,
                image: images.add(sdf_image(&grid, TextureUsages::empty())),
                voxelized: false,
            },
            AwaitingSdf,
        ));
    }
}

fn receive_voxelized(
    mut commands: Commands,
    done: Res<JobsDone<Voxelize>>,
    mut query: Query<&mut VoxelizedSdf>,
) {
    for (entity, image) in done.take() {
        // The entity may have been despawned meanwhile, or its grid replaced, as the room
        // its steps need changed; the new image is voxelized by a job of its own.
        let Ok(mut data) = query.get_mut(entity) else {
            continue;
        };
        if data.image.id() != image {
            continue;
        }
        data.voxelized = true;
        commands.entity(entity).remove::<AwaitingSdf>();
        info!("Queued the voxelization of entity {entity:?} on the GPU.");
    }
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
        let mut slabs = Slabs::new(bricks);
        let mut recorded = Vec::new();
        while !slabs.recorded() {
            let slab = slabs.next(1).expect("the slab before is done");
            let took = per_voxel * voxels(&slab) as u32;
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
        assert!(Slabs::new(0).recorded());
    }

    #[test]
    fn a_slab_waits_for_the_one_before() {
        let mut slabs = Slabs::new(100_000);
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
        // taking about `SLAB_TIME`.
        let per_voxel = Duration::from_micros(2);
        let slow = slabs(100_000, per_voxel);
        let took = |slab: &Range<u32>| per_voxel * voxels(slab) as u32;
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
        assert!(longest <= SLAB_TIME * 2, "a slab took {longest:?}");
        // At 1 ns a voxel, 100 ms is 100 million voxels: the slabs grow fourfold a time.
        let fast = slabs(1_000_000, Duration::from_nanos(1));
        let sizes: Vec<_> = fast.iter().map(|slab| slab.len()).collect();
        assert_eq!(&sizes[..3], &[359, 1436, 5744], "{sizes:?}");
    }

    #[test]
    fn a_slab_changes_size_by_at_most_fourfold() {
        assert_eq!(resized(10, 10, SLAB_TIME, Clock::Wall), 10);
        assert_eq!(resized(10, 10, SLAB_TIME / 2, Clock::Wall), 20);
        assert_eq!(resized(10, 10, Duration::ZERO, Clock::Wall), 40);
        assert_eq!(resized(10, 10, SLAB_TIME * 100, Clock::Wall), 3);
        assert_eq!(resized(1, 1, SLAB_TIME * 100, Clock::Wall), 1);
    }

    /// With two allowed in flight, a second slab is handed out while the first runs, and
    /// a third only once the first is done, sized from its time.
    #[test]
    fn two_slabs_may_be_in_flight() {
        let mut slabs = Slabs::new(100_000);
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

    /// A light mesh timed on the GPU takes two slabs: a first small one, then the rest.
    #[test]
    fn a_light_mesh_timed_on_the_gpu_takes_two_slabs() {
        let gpu = timed_slabs(20_000, Duration::from_nanos(2), Clock::Gpu);
        assert_eq!(gpu.len(), 2, "{gpu:?}");
        let wall = timed_slabs(20_000, Duration::from_nanos(2), Clock::Wall);
        assert!(wall.len() > 2, "{wall:?}");
    }

    /// The short slab ending the bricks is timed by the bricks it held, not the size asked
    /// for.
    #[test]
    fn a_short_slab_is_timed_by_the_bricks_it_held() {
        assert_eq!(resized(100, 20, SLAB_TIME / 5, Clock::Wall), 100);
        assert_eq!(resized(100, 20, SLAB_TIME, Clock::Wall), 25);
    }
}

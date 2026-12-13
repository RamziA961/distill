//! Voxelizes meshes with distill_gpu inside Bevy's render world, into a texture of their
//! own that script steps then read. Nothing here comes back to the CPU.
//!
//! A heavy mesh on a fine grid can take the GPU seconds, longer than drivers let one job
//! run before they reset the GPU, so a grid is filled a slab a frame, each sized from how
//! long the one before took.

use std::{
    collections::VecDeque,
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
use distill_core::{Bvh, SdfGrid};
use distill_gpu::{PassTimer, Slab, Voxelization, Voxelizer, check_sdf_format};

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
    /// Once the image is on the GPU: the mesh uploaded, and the slabs recorded so far.
    slabs: Option<(Voxelization, Slabs)>,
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

/// Splits a grid into slabs, each sized from how long the last one run took. Timed on the
/// GPU, two may be in flight, so the GPU need not wait a frame for the next; timed on the
/// wall clock, whose times would then overlap, one. Sizes count rows, along y, each whole along x: a slab of a layer's
/// rows or more is whole layers, along z; one of fewer is a band of rows in one layer, so a
/// grid with layers too big for one job is still split finely enough.
struct Slabs {
    /// The grid's rows in a layer, its layers, and voxels in a row.
    rows: u32,
    layers: u32,
    row_voxels: u64,
    /// The first row not yet recorded, and the layer it is in.
    row: u32,
    layer: u32,
    /// Rows the next slab holds.
    size: u32,
    /// The slabs in flight, oldest first: their rows, and how long each took.
    in_flight: VecDeque<(u32, Timing)>,
}

impl Slabs {
    fn new(grid: &SdfGrid) -> Self {
        let row_voxels = u64::from(grid.resolution.x.max(1));
        Self {
            rows: grid.resolution.y,
            layers: grid.resolution.z,
            row_voxels,
            row: 0,
            layer: 0,
            size: (FIRST_SLAB_VOXELS / row_voxels).clamp(1, u64::from(u32::MAX)) as u32,
            in_flight: VecDeque::new(),
        }
    }

    /// The next slab, or `None` while `most_in_flight` are still on the GPU.
    fn next(&mut self, most_in_flight: usize) -> Option<Slab> {
        while let Some((rows, timing)) = self.in_flight.front() {
            match timing() {
                Reading::Pending => break,
                Reading::Took(took, clock) => self.size = resized(self.size, *rows, took, clock),
                Reading::Unknown => {}
            }
            self.in_flight.pop_front();
        }
        if self.in_flight.len() >= most_in_flight {
            return None;
        }
        let slab = if self.row == 0 && self.size >= self.rows {
            let layers = self.layer..(self.layer + self.size / self.rows).min(self.layers);
            self.layer = layers.end;
            Slab {
                rows: 0..self.rows,
                layers,
            }
        } else {
            // A band of rows, or what is left of a layer begun in bands.
            let rows = self.row..(self.row + self.size).min(self.rows);
            let layer = self.layer;
            if rows.end == self.rows {
                (self.row, self.layer) = (0, layer + 1);
            } else {
                self.row = rows.end;
            }
            Slab {
                rows,
                layers: layer..layer + 1,
            }
        };
        Some(slab)
    }

    /// Whether every voxel has been recorded.
    fn recorded(&self) -> bool {
        self.layer >= self.layers
    }

    /// Waits for `slab`, just recorded, to be run, then sizes the next from what `timing`
    /// reads.
    fn sent(&mut self, slab: &Slab, timing: Timing) {
        let rows = (slab.rows.len() * slab.layers.len()) as u32;
        self.in_flight.push_back((rows, timing));
    }
}

/// Voxels in `slab` of a grid with `row_voxels` in a row.
fn voxels(slab: &Slab, row_voxels: u64) -> u64 {
    slab.rows.len() as u64 * slab.layers.len() as u64 * row_voxels
}

/// The size, in rows, for the next slab to take about [`SLAB_TIME`], given that `rows` took
/// `took` by `clock`: fewer than `size` when the slab ended a layer or the grid. It changes
/// `size` by at most [`MOST_SLAB_CHANGE`], or grows it by [`MOST_TIMED_SLAB_GROWTH`] when
/// timed on the GPU.
fn resized(size: u32, rows: u32, took: Duration, clock: Clock) -> u32 {
    let wanted = f64::from(rows) * SLAB_TIME.as_secs_f64() / took.as_secs_f64().max(1e-6);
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
            slabs: None,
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
        let (voxelization, slabs) = match &mut job.slabs {
            Some(slabs) => slabs,
            None => {
                let image = images.get(job.image)?;
                let voxelization = voxelizer.prepare(
                    device.wgpu_device(),
                    &job.bvh,
                    &job.grid,
                    &image.texture_view,
                );
                job.slabs.insert((voxelization, Slabs::new(&job.grid)))
            }
        };
        let timestamps = device
            .wgpu_device()
            .features()
            .contains(WgpuFeatures::TIMESTAMP_QUERY);
        let slab = slabs.next(if timestamps { 2 } else { 1 })?;
        debug!(
            rows = ?slab.rows,
            layers = ?slab.layers,
            voxels = voxels(&slab, slabs.row_voxels),
            "Voxelizing a slab."
        );
        // Steps that read the image are submitted after it, so the last slab needs no timing.
        let last = slabs.recorded();
        let timer = if last {
            None
        } else {
            PassTimer::new(device.wgpu_device(), queue)
        };
        voxelizer.record(
            device.wgpu_device(),
            encoder.get(),
            voxelization,
            &slab,
            timer.as_ref(),
        );
        if last {
            return Some(job.image);
        }
        let timing = match timer {
            Some(timer) => gpu_timing(timer, encoder),
            None => wall_timing(encoder),
        };
        slabs.sent(&slab, timing);
        None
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
    use bevy::math::{UVec3, Vec3};

    use super::*;

    fn grid(resolution: UVec3) -> SdfGrid {
        SdfGrid {
            min: Vec3::ZERO,
            voxel_size: 1.0,
            resolution,
        }
    }

    /// Slabs, recorded as the GPU finishes each, from a GPU taking `per_voxel` a voxel,
    /// timed on the wall clock.
    fn slabs(resolution: UVec3, per_voxel: Duration) -> Vec<Slab> {
        timed_slabs(resolution, per_voxel, Clock::Wall)
    }

    fn timed_slabs(resolution: UVec3, per_voxel: Duration, clock: Clock) -> Vec<Slab> {
        let mut slabs = Slabs::new(&grid(resolution));
        let mut recorded = Vec::new();
        while !slabs.recorded() {
            let slab = slabs.next(1).expect("the slab before is done");
            let voxels = voxels(&slab, slabs.row_voxels);
            let took = per_voxel * voxels as u32;
            slabs.sent(&slab, Box::new(move || Reading::Took(took, clock)));
            recorded.push(slab);
        }
        recorded
    }

    /// Each voxel's slab, in the order the slabs came.
    fn cover(resolution: UVec3, slabs: &[Slab]) -> Vec<usize> {
        let mut owner = vec![usize::MAX; (resolution.y * resolution.z) as usize];
        for (i, slab) in slabs.iter().enumerate() {
            for z in slab.layers.clone() {
                for y in slab.rows.clone() {
                    let row = &mut owner[(z * resolution.y + y) as usize];
                    assert_eq!(*row, usize::MAX, "row {y} of layer {z} twice: {slabs:?}");
                    *row = i;
                }
            }
        }
        owner
    }

    #[test]
    fn slabs_cover_every_row_once_in_order() {
        for (resolution, per_voxel) in [
            (UVec3::new(300, 200, 250), Duration::from_nanos(1)),
            (UVec3::new(300, 200, 250), Duration::from_micros(2)),
            (UVec3::new(2048, 2048, 8), Duration::from_micros(2)),
        ] {
            let slabs = slabs(resolution, per_voxel);
            let owner = cover(resolution, &slabs);
            assert!(owner.is_sorted(), "out of order or missed: {slabs:?}");
            assert!(
                slabs
                    .iter()
                    .all(|slab| !slab.rows.is_empty() && !slab.layers.is_empty())
            );
        }
    }

    #[test]
    fn a_slab_waits_for_the_one_before() {
        let mut slabs = Slabs::new(&grid(UVec3::splat(64)));
        assert_eq!(slabs.next(1).unwrap().layers, 0..64);
        let mut slabs = Slabs::new(&grid(UVec3::splat(512)));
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
        assert_eq!(second.layers.start, first.layers.end);
        assert_eq!(
            second.layers.len(),
            first.layers.len(),
            "unknown keeps the size"
        );
    }

    #[test]
    fn slabs_grow_on_a_fast_gpu_and_shrink_on_a_slow_one() {
        // A 512² layer at 2 µs a voxel takes half a second: slabs settle at a fifth of one.
        let slow = slabs(UVec3::new(512, 512, 16), Duration::from_micros(2));
        let rows: Vec<_> = slow.iter().map(|slab| slab.rows.len()).collect();
        // Past the first few, each is about 98 rows, but the band ending each layer.
        for layer in slow[4..].chunk_by(|a, b| a.layers == b.layers) {
            let (last, full) = layer.split_last().unwrap();
            assert!(
                full.iter()
                    .all(|slab| (90..=110).contains(&slab.rows.len())),
                "{rows:?}"
            );
            assert!(last.rows.len() <= 110, "{rows:?}");
        }
        // At 1 ns a voxel, 100 ms is 100 million voxels: the slabs grow fourfold a time.
        let fast = slabs(UVec3::new(512, 512, 512), Duration::from_nanos(1));
        let layers: Vec<_> = fast.iter().map(|slab| slab.layers.len()).collect();
        assert_eq!(&layers[..3], &[1, 4, 16], "{layers:?}");
        assert!(fast.len() < 8, "{layers:?}");
    }

    /// A layer of 4 million voxels, at 2 µs each, would take 8 s, past any driver's
    /// watchdog; its slabs are bands of rows that each take about [`SLAB_TIME`].
    #[test]
    fn a_layer_too_big_for_one_slab_is_split_into_bands_of_rows() {
        let per_voxel = Duration::from_micros(2);
        let slabs = slabs(UVec3::new(2048, 2048, 2), per_voxel);
        let took = |slab: &Slab| per_voxel * voxels(slab, 2048) as u32;
        // The first, before any is timed, takes what `FIRST_SLAB_VOXELS` does.
        assert!(took(&slabs[0]) < Duration::from_secs(1));
        let longest = slabs[1..].iter().map(took).max().unwrap();
        assert!(longest <= SLAB_TIME * 2, "a slab took {longest:?}");
        assert!(slabs.iter().all(|slab| slab.layers.len() == 1));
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
        let mut slabs = Slabs::new(&grid(UVec3::splat(512)));
        let pending = || -> Timing { Box::new(|| Reading::Pending) };
        let first = slabs.next(2).unwrap();
        let done = Arc::new(OnceLock::new());
        let read = done.clone();
        slabs.sent(
            &first,
            Box::new(move || *read.get().unwrap_or(&Reading::Pending)),
        );
        let second = slabs.next(2).expect("one is in flight");
        assert_eq!(second.layers.start, first.layers.end);
        slabs.sent(&second, pending());
        assert_eq!(slabs.next(2), None, "two are in flight");
        _ = done.set(Reading::Took(SLAB_TIME / 2, Clock::Gpu));
        let third = slabs.next(2).expect("the first is done");
        assert_eq!(third.layers.len(), 2 * first.layers.len());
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
        let resolution = UVec3::splat(256);
        let gpu = timed_slabs(resolution, Duration::from_nanos(2), Clock::Gpu);
        assert_eq!(gpu.len(), 2, "{gpu:?}");
        let wall = timed_slabs(resolution, Duration::from_nanos(2), Clock::Wall);
        assert!(wall.len() > 2, "{wall:?}");
    }

    /// The short band ending a layer is timed by the rows it held, not the size asked for.
    #[test]
    fn a_short_slab_is_timed_by_the_rows_it_held() {
        assert_eq!(resized(100, 20, SLAB_TIME / 5, Clock::Wall), 100);
        assert_eq!(resized(100, 20, SLAB_TIME, Clock::Wall), 25);
    }
}

//! Voxelizes meshes with distill_gpu inside Bevy's render world, into a sparse field of
//! their own that script steps then read. Nothing here comes back to the CPU but the
//! count of its bricks.
//!
//! The mesh is sampled sparsely: at every cell's corners, then finely only in the cells
//! near its surface, its bricks, which the GPU counts first. A heavy mesh on a fine grid
//! can still take the GPU seconds, longer than drivers let one job run before they reset
//! the GPU, so each part is recorded a slab a frame, each sized from how long the one
//! before took. A voxelized field is extended, with bricks for the cells its pipeline's
//! first step read without one, into a field of its own that replaces it once made.

use std::{
    collections::VecDeque,
    ops::Range,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use bevy::{
    ecs::system::{
        SystemParamItem,
        lifetimeless::{Read, SRes, SResMut},
    },
    prelude::*,
    render::{
        RenderApp,
        render_resource::{CommandEncoder, WgpuFeatures},
        renderer::{RenderAdapter, RenderDevice, RenderQueue},
    },
};
use distill_core::{BRICK, Bvh, SdfGrid};
use distill_gpu::{
    BRICK_VOXELS, BrickCount, Demand, PassTimer, ReadbackError, SparseSdf, Voxelization, Voxelizer,
    check_sdf_format,
};

use crate::{
    bvh::BvhData,
    render_jobs::{Encoder, JobsDone, RenderJob, add_render_jobs},
    sdf::{FieldHandle, FieldId, SparseFields},
    voxelization::{
        BrickBudget, Coarsened, GridRoom, Sides, VoxelResolution, VoxelizationSystems,
        VoxelizeTargetMarker,
    },
};

/// Voxels between the room left around the mesh and the grid's faces, along the longest
/// axis, so a surface at the edge of that room stays inside the grid.
pub(crate) const EDGE_MARGIN: u32 = 4;

/// An entity's mesh, voxelized: the grid it covers, in the mesh's space, and its field. Script steps read it to write the entity's [`crate::SdfData`].
#[derive(Component, Debug)]
pub struct VoxelizedSdf {
    pub grid: SdfGrid,
    /// The room left around the mesh's bounds, which the grid was fitted to.
    pub(crate) room: Sides,
    /// The resolution the grid was fitted with, and the most bricks it may take.
    resolution: u32,
    most_bricks: u32,
    /// The bricks its field holds, once voxelized.
    pub(crate) bricks: u32,
    /// The bricks the mesh itself took, before its field was extended for its steps.
    pub(crate) mesh_bricks: u32,
    pub(crate) field: FieldHandle,
    /// Whether the field has been submitted to the GPU.
    voxelized: bool,
    /// The field being made from `field` with bricks for more cells, those a pipeline's
    /// first step read without one, which replaces it once made; `field` serves meanwhile.
    extension: Option<Extension>,
}

/// A voxelized field on its way to being extended: see [`VoxelizedSdf`].
#[derive(Debug)]
struct Extension {
    field: FieldHandle,
    /// Which cells to give bricks.
    demand: Arc<Demand>,
}

impl VoxelizedSdf {
    pub fn is_voxelized(&self) -> bool {
        self.voxelized
    }

    /// Whether its field is being extended with more bricks.
    pub(crate) fn is_extending(&self) -> bool {
        self.extension.is_some()
    }

    /// The field the voxelizer is making: the extension, or the field.
    fn making(&self) -> &FieldHandle {
        self.extension
            .as_ref()
            .map_or(&self.field, |extension| &extension.field)
    }

    /// The resolution its grid was fitted with.
    pub(crate) fn resolution(&self) -> u32 {
        self.resolution
    }
}

/// Extends `entity`'s voxelized field, `voxelized`, with bricks for the cells `demand`
/// marks: a field of its own, which replaces the field once made.
pub(crate) fn extend_voxelized(
    commands: &mut Commands,
    entity: Entity,
    voxelized: &mut VoxelizedSdf,
    demand: Arc<Demand>,
) {
    voxelized.extension = Some(Extension {
        field: FieldHandle::new(),
        demand,
    });
    commands.entity(entity).insert(AwaitingSdf);
}

/// Marks an entity whose SDF has been requested but not yet written.
#[derive(Component)]
struct AwaitingSdf;

#[derive(Resource)]
struct GpuVoxelizer(Voxelizer);

/// Present in the main world when the voxelizer could not be built.
#[derive(Resource)]
struct VoxelizerUnavailable;

/// Voxelizing an entity's mesh into its [`VoxelizedSdf`]'s field, while it awaits it.
struct Voxelize;

struct Job {
    bvh: Bvh,
    grid: SdfGrid,
    field: FieldHandle,
    /// The field this one extends, kept until its bricks are copied, with its bricks and
    /// the demand on it.
    base: Option<(FieldHandle, u32, Arc<Demand>)>,
    /// The most bricks the budget allows.
    most_bricks: u32,
    stage: Stage,
}

/// How a [`Job`] ended, for its field.
enum Voxelized {
    /// Its field, now in [`SparseFields`], and how many bricks it took.
    Done { field: FieldId, bricks: u32 },
    /// Its cells near the surface took more bricks than the budget or the GPU allow.
    TooManyBricks {
        field: FieldId,
        bricks: u32,
        most: u32,
    },
    /// The GPU's count of its bricks could not be read back; it is not voxelized.
    Failed {
        field: FieldId,
        error: ReadbackError,
    },
}

/// How far a [`Job`] has got. Each part of the work that can be heavy is recorded a slab a
/// frame.
enum Stage {
    /// Not begun.
    Start,
    /// The coarse grid's layers recorded so far.
    Coarse(Voxelization, Slabs),
    /// The cells given bricks, waiting for the GPU to say how many.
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

/// Splits a part of the work, a run of items such as bricks or layers, into slabs, each
/// sized from how long the last one run took. Timed on the GPU, two may be in flight, so
/// the GPU need not wait a frame for the next; timed on the wall clock, whose times would
/// then overlap, one.
struct Slabs {
    /// The items to record.
    items: u32,
    /// Voxels or points each item samples, which sizes the first slab.
    item_voxels: u64,
    /// The first item not yet recorded.
    next: u32,
    /// Items the next slab holds.
    size: u32,
    /// The slabs in flight, oldest first: their items, and how long each took.
    in_flight: VecDeque<(u32, Timing)>,
}

impl Slabs {
    fn new(items: u32, item_voxels: u64) -> Self {
        Self {
            items,
            item_voxels,
            next: 0,
            size: (FIRST_SLAB_VOXELS / item_voxels.max(1)).clamp(1, u64::from(u32::MAX)) as u32,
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
        let slab = self.next..self.next.saturating_add(self.size).min(self.items);
        self.next = slab.end;
        Some(slab)
    }

    /// Whether every item has been recorded.
    fn recorded(&self) -> bool {
        self.next >= self.items
    }

    /// Voxels or points `slab` samples.
    fn voxels(&self, slab: &Range<u32>) -> u64 {
        slab.len() as u64 * self.item_voxels
    }

    /// Waits for `slab`, just recorded, to be run, then sizes the next from what `timing`
    /// reads.
    fn sent(&mut self, slab: &Range<u32>, timing: Timing) {
        self.in_flight.push_back((slab.len() as u32, timing));
    }
}

/// The size, in items, for the next slab to take about [`SLAB_TIME`], given that `items`
/// took `took` by `clock`: fewer than `size` when the slab ended the work. It
/// changes `size` by at most [`MOST_SLAB_CHANGE`], or grows it by
/// [`MOST_TIMED_SLAB_GROWTH`] when timed on the GPU.
fn resized(size: u32, items: u32, took: Duration, clock: Clock) -> u32 {
    let wanted = f64::from(items) * SLAB_TIME.as_secs_f64() / took.as_secs_f64().max(1e-6);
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
    /// Each field is voxelized once: a new grid comes with a new field.
    type Key = FieldId;
    type Job = Job;
    /// The field voxelized, which may since have been replaced by one on another grid, or
    /// why it could not be.
    type Done = Voxelized;
    type Param = (
        Option<SRes<GpuVoxelizer>>,
        SRes<RenderQueue>,
        SResMut<SparseFields>,
    );

    const LABEL: &'static str = "distill voxelize";

    fn key((_, data): &(&BvhData, &VoxelizedSdf)) -> FieldId {
        data.making().id()
    }

    fn job((BvhData(bvh), data): (&BvhData, &VoxelizedSdf)) -> Job {
        Job {
            bvh: bvh.clone(),
            grid: data.grid,
            field: data.making().clone(),
            base: data
                .extension
                .as_ref()
                .map(|extension| (data.field.clone(), data.bricks, extension.demand.clone())),
            most_bricks: data.most_bricks,
            stage: Stage::Start,
        }
    }

    fn record(
        job: &mut Job,
        (voxelizer, queue, fields): &mut SystemParamItem<Self::Param>,
        device: &RenderDevice,
        encoder: &mut Encoder,
    ) -> Option<Self::Done> {
        // Without a voxelizer the main world never asks; see `queue_voxelization`.
        let voxelizer = &voxelizer.as_ref()?.0;
        let wgpu_device = device.wgpu_device();
        loop {
            match std::mem::replace(&mut job.stage, Stage::Start) {
                Stage::Start => {
                    if let Some((base, bricks, demand)) = &job.base {
                        let base = fields.get(base.id())?.clone();
                        let voxelization = voxelizer.prepare_extension(
                            wgpu_device,
                            &job.bvh,
                            base,
                            *bricks,
                            demand,
                        );
                        let count = voxelizer.record_extend(encoder.get(), &voxelization);
                        let start = count.clone();
                        encoder.after_submit(move || start.start());
                        job.stage = Stage::Counting(voxelization, count);
                        return None;
                    }
                    let voxelization = voxelizer.prepare(wgpu_device, &job.bvh, &job.grid);
                    let (layers, points) = voxelization.coarse_layers();
                    job.stage = Stage::Coarse(voxelization, Slabs::new(layers, points));
                }
                Stage::Coarse(voxelization, mut slabs) => {
                    let last = record_slab(&mut slabs, device, queue, encoder, |e, part, t| {
                        voxelizer.record_coarse(wgpu_device, e, &voxelization, part, t);
                    });
                    if last != Some(true) {
                        job.stage = Stage::Coarse(voxelization, slabs);
                        return None;
                    }
                    let count = voxelizer.record_choose(encoder.get(), &voxelization);
                    let start = count.clone();
                    encoder.after_submit(move || start.start());
                    job.stage = Stage::Counting(voxelization, count);
                    return None;
                }
                Stage::Counting(mut voxelization, count) => match count.poll(wgpu_device) {
                    None => {
                        job.stage = Stage::Counting(voxelization, count);
                        return None;
                    }
                    Some(Err(error)) => {
                        // As with every readback, a failure means the GPU is in trouble:
                        // starting again would only repeat the work each frame.
                        return Some(Voxelized::Failed {
                            field: job.field.id(),
                            error,
                        });
                    }
                    Some(Ok(bricks)) => {
                        let cells = ((job.grid.resolution + BRICK - 1) / BRICK).element_product();
                        let first = voxelization.first_new_brick();
                        if voxelization.is_extension() {
                            info!(
                                bricks,
                                cells,
                                "Sampling the mesh finely in {} more cells, {bricks} of \
                                 {cells} in all, where its steps read it.",
                                bricks - first
                            );
                        } else {
                            info!(
                                bricks,
                                cells, "Sampling the mesh finely in {bricks} of {cells} cells."
                            );
                        }
                        let most = job.most_bricks.min(SparseSdf::most_bricks(wgpu_device));
                        if bricks > most
                            || voxelizer
                                .give_pool(wgpu_device, &mut voxelization, bricks)
                                .is_err()
                        {
                            return Some(Voxelized::TooManyBricks {
                                field: job.field.id(),
                                bricks,
                                most,
                            });
                        }
                        voxelizer.record_copy_base(wgpu_device, encoder.get(), &voxelization);
                        // The bricks a field extended had are copied: only the new ones
                        // are sampled.
                        let slabs = Slabs::new(bricks - first, u64::from(BRICK_VOXELS));
                        job.stage = Stage::Bricks(voxelization, slabs);
                    }
                },
                Stage::Bricks(voxelization, mut slabs) => {
                    let first = voxelization.first_new_brick();
                    let last = record_slab(&mut slabs, device, queue, encoder, |e, part, t| {
                        let part = part.start + first..part.end + first;
                        voxelizer.record_bricks(wgpu_device, e, &voxelization, part, t);
                    });
                    if last != Some(true) {
                        job.stage = Stage::Bricks(voxelization, slabs);
                        return None;
                    }
                    fields.insert(&job.field, Arc::new(voxelization.into_field()));
                    // The field extended is no longer needed.
                    job.base = None;
                    // The bricks' slabs were one item a brick, past those copied.
                    return Some(Voxelized::Done {
                        field: job.field.id(),
                        bricks: first + slabs.items,
                    });
                }
            }
        }
    }
}

/// Records the next of `slabs` with `record`, timed unless it is the last, as what reads
/// the work is submitted after it. `None` while the GPU is still busy with those before;
/// otherwise whether every slab has now been recorded.
fn record_slab(
    slabs: &mut Slabs,
    device: &RenderDevice,
    queue: &RenderQueue,
    encoder: &mut Encoder,
    record: impl FnOnce(&mut CommandEncoder, Range<u32>, Option<&PassTimer>),
) -> Option<bool> {
    if slabs.recorded() {
        return Some(true);
    }
    let wgpu_device = device.wgpu_device();
    let timestamps = wgpu_device
        .features()
        .contains(WgpuFeatures::TIMESTAMP_QUERY);
    let slab = slabs.next(if timestamps { 2 } else { 1 })?;
    debug!(part = ?slab, voxels = slabs.voxels(&slab), "Voxelizing a slab.");
    let last = slabs.recorded();
    let timer = if last {
        None
    } else {
        PassTimer::new(wgpu_device, queue)
    };
    record(encoder.get(), slab.clone(), timer.as_ref());
    if !last {
        let timing = match timer {
            Some(timer) => gpu_timing(timer, encoder),
            None => wall_timing(encoder),
        };
        slabs.sent(&slab, timing);
    }
    Some(last)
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
        render_app.init_resource::<SparseFields>();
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

/// Gives each mesh with a BVH a grid and a field for the render world to fill.
/// The grid is fitted to the mesh's bounds and the [`GridRoom`] around them, once that is
/// known; without one, to the bounds alone.
#[allow(clippy::type_complexity)]
fn queue_voxelization(
    mut commands: Commands,
    meshes: Query<
        (Entity, &BvhData, Option<&GridRoom>, Option<&Coarsened>),
        (With<VoxelizeTargetMarker>, Without<VoxelizedSdf>),
    >,
    unavailable: Option<Res<VoxelizerUnavailable>>,
    resolution: Res<VoxelResolution>,
    budget: Res<BrickBudget>,
    device: Option<Res<RenderDevice>>,
) {
    for (entity, BvhData(bvh), room, coarsened) in meshes.iter() {
        let resolution = Coarsened::resolution(coarsened, *resolution);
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

        let bounds = room.around(&bvh.bounds());
        let mut fitted = SdfGrid::fit(&bounds, resolution, EDGE_MARGIN);
        // Finer than the GPU's buffers hold the field at: as fine as they do.
        let fits = |grid: &SdfGrid| {
            device
                .as_ref()
                .is_none_or(|device| SparseSdf::fits(device.wgpu_device(), grid))
        };
        let mut most = resolution;
        while let Ok(grid) = &fitted
            && !fits(grid)
        {
            most = most * 15 / 16;
            fitted = SdfGrid::fit(&bounds, most, EDGE_MARGIN);
        }
        if most < resolution {
            warn!(
                "Entity {entity:?}'s field is too fine at resolution {resolution} for this \
                 GPU's buffers; voxelizing it at {most}."
            );
        }
        let grid = match fitted {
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
                field: FieldHandle::new(),
                resolution,
                most_bricks: budget.bricks(),
                bricks: 0,
                mesh_bricks: 0,
                voxelized: false,
                extension: None,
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
    for (entity, done) in done.take() {
        let (Voxelized::Done { field, .. }
        | Voxelized::TooManyBricks { field, .. }
        | Voxelized::Failed { field, .. }) = done;
        // The entity may have been despawned meanwhile, or its grid replaced, as the room
        // its steps need changed; the new field is voxelized by a job of its own.
        let Ok(mut data) = query.get_mut(entity) else {
            continue;
        };
        if data.making().id() != field {
            continue;
        }
        if let Voxelized::Failed { error, .. } = &done {
            error!(
                "Cannot voxelize entity {entity:?}'s mesh: its bricks' count did not come \
                 back: {error}"
            );
            // An extension that failed leaves the field it was to extend.
            data.extension = None;
            commands.entity(entity).remove::<AwaitingSdf>();
            continue;
        }
        if let Voxelized::TooManyBricks { bricks, most, .. } = done {
            let resolution = Coarsened::refit(data.resolution, bricks, most);
            warn!(
                bricks,
                most,
                "Entity {entity:?}'s mesh takes {bricks} bricks at resolution {}, more than \
                 the {most} allowed; voxelizing it at {resolution} instead.",
                data.resolution
            );
            commands
                .entity(entity)
                .remove::<(AwaitingSdf, VoxelizedSdf)>()
                .insert(Coarsened {
                    resolution,
                    bricks,
                    most,
                });
            continue;
        }
        if let Voxelized::Done { bricks, .. } = done {
            data.bricks = bricks;
        }
        match data.extension.take() {
            Some(extension) => data.field = extension.field,
            None => data.mesh_bricks = data.bricks,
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
        // taking about `SLAB_TIME`.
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

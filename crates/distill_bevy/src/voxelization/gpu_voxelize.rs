//! Voxelizes meshes with distill_gpu inside Bevy's render world, into a texture of their
//! own that script steps then read. Nothing here comes back to the CPU.
//!
//! A heavy mesh on a fine grid can take the GPU seconds, longer than drivers let one job
//! run before they reset the GPU, so a grid is filled a slab a frame, each sized from how
//! long the one before took.

use std::{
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
        RenderApp, render_asset::RenderAssets, render_resource::TextureUsages,
        renderer::RenderDevice, texture::GpuImage,
    },
};
use distill_core::{Bvh, SdfGrid};
use distill_gpu::{Slab, Voxelization, Voxelizer};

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

/// The most a slab grows or shrinks from the one before, so one odd timing cannot swing it.
const MOST_SLAB_CHANGE: f64 = 4.0;

/// Splits a grid into slabs, one in flight at a time, each sized from how long the one
/// before took to run. Sizes count rows, along y, each whole along x: a slab of a layer's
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
    /// The slab in flight: its rows, when it was recorded, and, once the GPU has run it,
    /// when that was.
    in_flight: Option<(u32, Instant, Arc<OnceLock<Instant>>)>,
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
            in_flight: None,
        }
    }

    /// The next slab, or `None` while the one before is still on the GPU.
    fn next(&mut self) -> Option<Slab> {
        if let Some((rows, recorded, done)) = &self.in_flight {
            let took = done.get()?.saturating_duration_since(*recorded);
            self.size = resized(self.size, *rows, took);
            self.in_flight = None;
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

    /// Starts timing `slab`, just recorded: call what it returns once the GPU has run it.
    fn time(&mut self, slab: &Slab) -> impl FnOnce() + Send + 'static {
        let rows = (slab.rows.len() * slab.layers.len()) as u32;
        let done = Arc::new(OnceLock::new());
        self.in_flight = Some((rows, Instant::now(), done.clone()));
        move || _ = done.set(Instant::now())
    }
}

/// Voxels in `slab` of a grid with `row_voxels` in a row.
fn voxels(slab: &Slab, row_voxels: u64) -> u64 {
    slab.rows.len() as u64 * slab.layers.len() as u64 * row_voxels
}

/// The size, in rows, for the next slab to take about [`SLAB_TIME`], given that `rows` took
/// `took`: fewer than `size` when the slab ended a layer or the grid. It changes `size` by
/// at most [`MOST_SLAB_CHANGE`].
fn resized(size: u32, rows: u32, took: Duration) -> u32 {
    let wanted = f64::from(rows) * SLAB_TIME.as_secs_f64() / took.as_secs_f64().max(1e-6);
    let size = f64::from(size);
    (wanted
        .clamp(size / MOST_SLAB_CHANGE, size * MOST_SLAB_CHANGE)
        .round() as u32)
        .max(1)
}

impl RenderJob for Voxelize {
    type Request = (Read<BvhData>, Read<VoxelizedSdf>);
    type Filter = With<AwaitingSdf>;
    /// Each image is voxelized once: a new grid comes with a new image.
    type Key = AssetId<Image>;
    type Job = Job;
    /// The image voxelized, which may since have been replaced by one on another grid.
    type Done = AssetId<Image>;
    type Param = (Option<SRes<GpuVoxelizer>>, SRes<RenderAssets<GpuImage>>);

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
        (voxelizer, images): &mut SystemParamItem<Self::Param>,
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
        let slab = slabs.next()?;
        debug!(
            rows = ?slab.rows,
            layers = ?slab.layers,
            voxels = voxels(&slab, slabs.row_voxels),
            "Voxelizing a slab."
        );
        voxelizer.record(device.wgpu_device(), encoder.get(), voxelization, &slab);
        // Steps that read the image are submitted after it, so the last slab needs no timing.
        if slabs.recorded() {
            return Some(job.image);
        }
        encoder.when_done(slabs.time(&slab));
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

    /// Slabs, recorded as the GPU finishes each, from a GPU taking `per_voxel` a voxel.
    fn slabs(resolution: UVec3, per_voxel: Duration) -> Vec<Slab> {
        let mut slabs = Slabs::new(&grid(resolution));
        let mut recorded = Vec::new();
        while !slabs.recorded() {
            let slab = slabs.next().expect("the slab before is done");
            let voxels = voxels(&slab, slabs.row_voxels);
            _ = slabs.time(&slab);
            recorded.push(slab);
            let (_, start, done) = slabs.in_flight.as_ref().unwrap();
            _ = done.set(*start + per_voxel * voxels as u32);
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
        assert_eq!(slabs.next().unwrap().layers, 0..64);
        let mut slabs = Slabs::new(&grid(UVec3::splat(512)));
        let first = slabs.next().unwrap();
        let done = slabs.time(&first);
        assert_eq!(slabs.next(), None, "a slab is still on the GPU");
        done();
        assert_eq!(slabs.next().unwrap().layers.start, first.layers.end);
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
        assert_eq!(resized(10, 10, SLAB_TIME), 10);
        assert_eq!(resized(10, 10, SLAB_TIME / 2), 20);
        assert_eq!(resized(10, 10, Duration::ZERO), 40);
        assert_eq!(resized(10, 10, SLAB_TIME * 100), 3);
        assert_eq!(resized(1, 1, SLAB_TIME * 100), 1);
    }

    /// The short band ending a layer is timed by the rows it held, not the size asked for.
    #[test]
    fn a_short_slab_is_timed_by_the_rows_it_held() {
        assert_eq!(resized(100, 20, SLAB_TIME / 5), 100);
        assert_eq!(resized(100, 20, SLAB_TIME), 25);
    }
}

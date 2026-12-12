//! Voxelizes meshes with distill_gpu inside Bevy's render world, into a texture of their
//! own that script steps then read. Nothing here comes back to the CPU.
//!
//! A heavy mesh on a fine grid can take the GPU seconds, longer than drivers let one job
//! run before they reset the GPU, so a grid is filled a slab of layers a frame, each slab
//! sized from how long the one before took.

use std::{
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
        RenderApp, render_asset::RenderAssets, render_resource::TextureUsages,
        renderer::RenderDevice, texture::GpuImage,
    },
};
use distill_core::{Bvh, SdfGrid};
use distill_gpu::{Voxelization, Voxelizer};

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
/// even for a mesh of millions of triangles.
const FIRST_SLAB_VOXELS: u64 = 1 << 18;

/// The most a slab grows or shrinks from the one before, so one odd timing cannot swing it.
const MOST_SLAB_CHANGE: f64 = 4.0;

/// Splits a grid's layers into slabs, one in flight at a time, each sized from how long the
/// one before took to run.
struct Slabs {
    /// Layers along z, and voxels in each.
    layers: u32,
    layer_voxels: u64,
    /// The first layer not yet recorded, and how many the next slab holds.
    next: u32,
    size: u32,
    /// When the slab in flight was recorded, and, once the GPU has run it, when that was.
    in_flight: Option<(Instant, Arc<OnceLock<Instant>>)>,
}

impl Slabs {
    fn new(grid: &SdfGrid) -> Self {
        let layer_voxels = u64::from(grid.resolution.x) * u64::from(grid.resolution.y);
        Self {
            layers: grid.resolution.z,
            layer_voxels,
            next: 0,
            size: (FIRST_SLAB_VOXELS / layer_voxels.max(1)).clamp(1, u64::from(u32::MAX)) as u32,
            in_flight: None,
        }
    }

    /// The layers of the next slab, or `None` while the one before is still on the GPU.
    fn next(&mut self) -> Option<Range<u32>> {
        if let Some((recorded, done)) = &self.in_flight {
            let took = done.get()?.saturating_duration_since(*recorded);
            self.size = resized(self.size, took);
            self.in_flight = None;
        }
        let first = self.next;
        self.next = (first + self.size).min(self.layers);
        Some(first..self.next)
    }

    /// Whether every layer has been recorded.
    fn recorded(&self) -> bool {
        self.next >= self.layers
    }

    /// Starts timing the slab just recorded: call what it returns once the GPU has run it.
    fn time(&mut self) -> impl FnOnce() + Send + 'static {
        let done = Arc::new(OnceLock::new());
        self.in_flight = Some((Instant::now(), done.clone()));
        move || _ = done.set(Instant::now())
    }

    /// Voxels the next slab holds, for logging.
    fn voxels(&self) -> u64 {
        u64::from(self.size) * self.layer_voxels
    }
}

/// A slab of `size` layers that took `took` resized so the next takes about [`SLAB_TIME`].
fn resized(size: u32, took: Duration) -> u32 {
    let scale = (SLAB_TIME.as_secs_f64() / took.as_secs_f64().max(1e-6))
        .clamp(1.0 / MOST_SLAB_CHANGE, MOST_SLAB_CHANGE);
    ((f64::from(size) * scale).round() as u32).max(1)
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
        let layers = slabs.next()?;
        debug!(?layers, voxels = slabs.voxels(), "Voxelizing a slab.");
        voxelizer.record(device.wgpu_device(), encoder.get(), voxelization, layers);
        // Steps that read the image are submitted after it, so the last slab needs no timing.
        if slabs.recorded() {
            return Some(job.image);
        }
        encoder.when_done(slabs.time());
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
    fn slabs(resolution: UVec3, per_voxel: Duration) -> Vec<Range<u32>> {
        let mut slabs = Slabs::new(&grid(resolution));
        let mut recorded = Vec::new();
        while !slabs.recorded() {
            let layers = slabs.next().expect("the slab before is done");
            let voxels = u64::from(layers.len() as u32) * slabs.layer_voxels;
            recorded.push(layers);
            _ = slabs.time();
            let (start, done) = slabs.in_flight.as_ref().unwrap();
            _ = done.set(*start + per_voxel * voxels as u32);
        }
        recorded
    }

    #[test]
    fn slabs_cover_every_layer_once_in_order() {
        for per_voxel in [Duration::from_nanos(1), Duration::from_micros(2)] {
            let resolution = UVec3::new(300, 200, 250);
            let slabs = slabs(resolution, per_voxel);
            assert_eq!(slabs.first().unwrap().start, 0);
            assert_eq!(slabs.last().unwrap().end, resolution.z);
            for pair in slabs.windows(2) {
                assert_eq!(pair[0].end, pair[1].start, "{slabs:?}");
                assert!(!pair[0].is_empty(), "{slabs:?}");
            }
        }
    }

    #[test]
    fn a_slab_waits_for_the_one_before() {
        let mut slabs = Slabs::new(&grid(UVec3::splat(64)));
        assert_eq!(slabs.next(), Some(0..64));
        let mut slabs = Slabs::new(&grid(UVec3::splat(512)));
        let first = slabs.next().unwrap();
        let done = slabs.time();
        assert_eq!(slabs.next(), None, "a slab is still on the GPU");
        done();
        assert_eq!(slabs.next().unwrap().start, first.end);
    }

    #[test]
    fn slabs_grow_on_a_fast_gpu_and_shrink_on_a_slow_one() {
        // A 512² layer at 2 µs a voxel takes half a second: slabs settle at one layer.
        let slow = slabs(UVec3::new(512, 512, 64), Duration::from_micros(2));
        assert!(slow.iter().skip(1).all(|layers| layers.len() == 1), "{slow:?}");
        // At 1 ns a voxel, 100 ms is 100 million voxels: the slabs grow fourfold a time.
        let fast = slabs(UVec3::new(512, 512, 512), Duration::from_nanos(1));
        let sizes: Vec<_> = fast.iter().map(ExactSizeIterator::len).collect();
        assert_eq!(&sizes[..3], &[1, 4, 16], "{sizes:?}");
        assert!(fast.len() < 8, "{sizes:?}");
    }

    #[test]
    fn a_slab_changes_size_by_at_most_fourfold() {
        assert_eq!(resized(10, SLAB_TIME), 10);
        assert_eq!(resized(10, SLAB_TIME / 2), 20);
        assert_eq!(resized(10, Duration::ZERO), 40);
        assert_eq!(resized(10, SLAB_TIME * 100), 3);
        assert_eq!(resized(1, SLAB_TIME * 100), 1);
    }
}

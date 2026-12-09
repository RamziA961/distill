//! Voxelizes meshes with distill_gpu inside Bevy's render world, into a texture of their
//! own that script steps then read. Nothing here comes back to the CPU.

use std::sync::{Mutex, mpsc};

use bevy::{
    ecs::entity::EntityHashSet,
    platform::collections::HashMap,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        render_asset::RenderAssets,
        render_resource::{CommandEncoderDescriptor, TextureUsages},
        renderer::{RenderDevice, RenderQueue},
        texture::GpuImage,
    },
};
use distill_core::{Bvh, SdfGrid};
use distill_gpu::Voxelizer;

use crate::{
    bvh::BvhData,
    sdf::sdf_image,
    voxelization::{VoxelResolution, VoxelizationSystems, VoxelizeTargetMarker},
};

/// Room around the mesh for scripts that grow it, as a fraction of its longest side on each
/// side. Until steps can say how far they reach, every grid gets the same.
const GROWTH_MARGIN: f32 = 0.1;
/// Voxels between the grown mesh and the grid's faces, so its surface stays inside.
const EDGE_MARGIN: u32 = 4;

/// Voxels between the mesh's bounds and the grid's faces along the longest axis:
/// [`EDGE_MARGIN`], plus room for [`GROWTH_MARGIN`] of the voxels the mesh spans. With `g`
/// growth voxels the mesh spans `resolution - 2 * (g + EDGE_MARGIN)`, so `g` is
/// `GROWTH_MARGIN` of that.
fn grid_margin(resolution: u32) -> u32 {
    let spare = resolution.saturating_sub(2 * EDGE_MARGIN) as f32;
    let growth = GROWTH_MARGIN * spare / (1.0 + 2.0 * GROWTH_MARGIN);
    growth.ceil() as u32 + EDGE_MARGIN
}

/// An entity's mesh, voxelized: the grid it covers, in the mesh's space, and the image
/// holding the field. Script steps read it to write the entity's [`crate::SdfData`].
#[derive(Component, Debug)]
pub struct VoxelizedSdf {
    pub grid: SdfGrid,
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

/// Sent from the render world once an entity's mesh has been submitted to the GPU.
struct Voxelized {
    entity: Entity,
}

#[derive(Resource)]
struct VoxelizedReceiver(Mutex<mpsc::Receiver<Voxelized>>);

#[derive(Resource)]
struct VoxelizedSender(mpsc::Sender<Voxelized>);

#[derive(Resource)]
struct GpuVoxelizer(Voxelizer);

/// Present in the main world when the voxelizer could not be built.
#[derive(Resource)]
struct VoxelizerUnavailable;

struct Job {
    bvh: Bvh,
    grid: SdfGrid,
    image: AssetId<Image>,
}

/// Render-world work queue, keyed by the main-world entity.
#[derive(Resource, Default)]
struct Jobs {
    /// Extracted and waiting for their image to reach the GPU.
    pending: HashMap<Entity, Job>,
    /// Submitted, until the main world hears about it; kept so they are not extracted again.
    submitted: EntityHashSet,
}

pub struct GpuVoxelizePlugin;

impl Plugin for GpuVoxelizePlugin {
    fn build(&self, app: &mut App) {
        let (sender, receiver) = mpsc::channel();
        app.insert_resource(VoxelizedReceiver(Mutex::new(receiver)))
            .add_systems(
                Update,
                (queue_voxelization, receive_voxelized).in_set(VoxelizationSystems),
            );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .insert_resource(VoxelizedSender(sender))
            .init_resource::<Jobs>()
            .add_systems(ExtractSchedule, extract_jobs)
            .add_systems(
                Render,
                run_jobs
                    .after(RenderSystems::PrepareAssets)
                    .before(RenderSystems::Render)
                    .run_if(resource_exists::<GpuVoxelizer>),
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
#[allow(clippy::type_complexity)]
fn queue_voxelization(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    meshes: Query<(Entity, &BvhData), (With<VoxelizeTargetMarker>, Without<VoxelizedSdf>)>,
    unavailable: Option<Res<VoxelizerUnavailable>>,
    resolution: Res<VoxelResolution>,
) {
    let VoxelResolution(resolution) = *resolution;
    for (entity, BvhData(bvh)) in meshes.iter() {
        if unavailable.is_some() {
            warn!("Cannot voxelize entity {entity:?}: the voxelizer is unavailable.");
            commands.entity(entity).remove::<VoxelizeTargetMarker>();
            continue;
        }

        let grid = match SdfGrid::fit(&bvh.bounds(), resolution, grid_margin(resolution)) {
            Ok(grid) => grid,
            Err(error) => {
                error!("Cannot voxelize entity {entity:?}: {error}");
                commands.entity(entity).remove::<VoxelizeTargetMarker>();
                continue;
            }
        };

        info!(
            triangles = bvh.triangles().len(),
            resolution = grid.resolution,
            "Voxelizing entity {entity:?}."
        );
        commands.entity(entity).insert((
            VoxelizedSdf {
                grid,
                image: images.add(sdf_image(&grid, TextureUsages::empty())),
                voxelized: false,
            },
            AwaitingSdf,
        ));
    }
}

type Awaiting<'w, 's> =
    Query<'w, 's, (Entity, &'static BvhData, &'static VoxelizedSdf), With<AwaitingSdf>>;

fn extract_jobs(mut jobs: ResMut<Jobs>, awaiting: Extract<Awaiting>) {
    let Jobs { pending, submitted } = &mut *jobs;
    // Forget meshes that were despawned or are done.
    pending.retain(|entity, _| awaiting.contains(*entity));
    submitted.retain(|entity| awaiting.contains(*entity));
    for (entity, BvhData(bvh), data) in awaiting.iter() {
        if pending.contains_key(&entity) || submitted.contains(&entity) {
            continue;
        }
        pending.insert(
            entity,
            Job {
                bvh: bvh.clone(),
                grid: data.grid,
                image: data.image.id(),
            },
        );
    }
}

/// Records every job whose image is on the GPU into one encoder, before this frame draws.
fn run_jobs(
    mut jobs: ResMut<Jobs>,
    voxelizer: Res<GpuVoxelizer>,
    images: Res<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    sender: Res<VoxelizedSender>,
) {
    let Jobs { pending, submitted } = &mut *jobs;
    let mut encoder = None;
    let mut done = Vec::new();
    pending.retain(|&entity, job| {
        let Some(image) = images.get(job.image) else {
            return true;
        };
        let encoder = encoder.get_or_insert_with(|| {
            device.create_command_encoder(&CommandEncoderDescriptor {
                label: Some("distill voxelize"),
            })
        });
        voxelizer.0.voxelize(
            device.wgpu_device(),
            encoder,
            &job.bvh,
            &job.grid,
            &image.texture_view,
        );
        done.push(Voxelized { entity });
        false
    });

    let Some(encoder) = encoder else { return };
    queue.submit([encoder.finish()]);
    for voxelized in done {
        submitted.insert(voxelized.entity);
        // The receiver lives as long as the app.
        _ = sender.0.send(voxelized);
    }
}

fn receive_voxelized(
    mut commands: Commands,
    receiver: Res<VoxelizedReceiver>,
    mut query: Query<&mut VoxelizedSdf>,
) {
    let receiver = receiver.0.lock().unwrap_or_else(|e| e.into_inner());
    for Voxelized { entity } in receiver.try_iter() {
        // The entity may have been despawned meanwhile.
        let Ok(mut data) = query.get_mut(entity) else {
            continue;
        };
        data.voxelized = true;
        commands.entity(entity).remove::<AwaitingSdf>();
        info!("Queued the voxelization of entity {entity:?} on the GPU.");
    }
}

//! Voxelizes meshes with distill_gpu inside Bevy's render world, straight into the texture
//! the raymarcher samples. The SDF only comes back to the CPU when export or snapshots ask
//! for it.

use std::sync::{Mutex, mpsc};

use bevy::{
    asset::RenderAssetUsages,
    ecs::entity::EntityHashSet,
    image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    platform::collections::HashMap,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        render_asset::RenderAssets,
        render_resource::{CommandEncoderDescriptor, Texture},
        renderer::{RenderDevice, RenderQueue},
        texture::GpuImage,
    },
};
use distill_core::{Bvh, SdfGrid};
use distill_gpu::{ReadbackError, Voxelizer};

use crate::{bvh::BvhData, voxelization::VoxelizeTargetMarker};

/// Voxels along each side of the grid.
const RESOLUTION: u32 = 128;
/// Voxels between the mesh's bounds and the grid's faces along the longest axis.
const GRID_MARGIN: u32 = 4;

/// An entity's SDF: the grid it covers, in the mesh's space, and the image holding it.
#[derive(Component, Debug)]
pub struct VoxelizationData {
    pub grid: SdfGrid,
    pub sdf: Handle<Image>,
    /// The texture behind `sdf`, set once the GPU has been asked to fill it.
    texture: Option<Texture>,
}

impl VoxelizationData {
    pub fn is_computed(&self) -> bool {
        self.texture.is_some()
    }

    /// Copies the SDF back to the CPU, blocking until the GPU is done. `None` until the
    /// SDF is computed.
    pub fn read_back(
        &self,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Option<Result<Vec<f32>, ReadbackError>> {
        let texture = self.texture.as_ref()?;
        Some(distill_gpu::read_sdf(
            device.wgpu_device(),
            queue,
            texture,
            &self.grid,
        ))
    }
}

/// Marks an entity whose SDF has been requested but not yet written.
#[derive(Component)]
struct AwaitingSdf;

/// Sent from the render world once an entity's SDF has been submitted to the GPU.
struct Voxelized {
    entity: Entity,
    texture: Texture,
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
            .add_systems(Update, (queue_voxelization, receive_voxelized));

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
    meshes: Query<(Entity, &BvhData), (With<VoxelizeTargetMarker>, Without<VoxelizationData>)>,
    unavailable: Option<Res<VoxelizerUnavailable>>,
) {
    for (entity, BvhData(bvh)) in meshes.iter() {
        if unavailable.is_some() {
            warn!("Cannot voxelize entity {entity:?}: the voxelizer is unavailable.");
            commands.entity(entity).remove::<VoxelizeTargetMarker>();
            continue;
        }

        let grid = match SdfGrid::fit(&bvh.bounds(), RESOLUTION, GRID_MARGIN) {
            Ok(grid) => grid,
            Err(error) => {
                error!("Cannot voxelize entity {entity:?}: {error}");
                commands.entity(entity).remove::<VoxelizeTargetMarker>();
                continue;
            }
        };

        let descriptor = distill_gpu::sdf_texture_descriptor(&grid);
        // Only the render world needs the image; its data never exists on the CPU.
        let mut image = Image::new_uninit(
            descriptor.size,
            descriptor.dimension,
            descriptor.format,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.texture_descriptor = descriptor;
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            ..default()
        });

        info!(
            triangles = bvh.triangles().len(),
            resolution = grid.resolution,
            "Voxelizing entity {entity:?}."
        );
        commands.entity(entity).insert((
            VoxelizationData {
                grid,
                sdf: images.add(image),
                texture: None,
            },
            AwaitingSdf,
        ));
    }
}

type Awaiting<'w, 's> =
    Query<'w, 's, (Entity, &'static BvhData, &'static VoxelizationData), With<AwaitingSdf>>;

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
                image: data.sdf.id(),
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
        done.push(Voxelized {
            entity,
            texture: image.texture.clone(),
        });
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
    mut query: Query<&mut VoxelizationData>,
) {
    let receiver = receiver.0.lock().unwrap_or_else(|e| e.into_inner());
    for Voxelized { entity, texture } in receiver.try_iter() {
        // The entity may have been despawned meanwhile.
        let Ok(mut data) = query.get_mut(entity) else {
            continue;
        };
        data.texture = Some(texture);
        commands.entity(entity).remove::<AwaitingSdf>();
        info!("Queued the SDF of entity {entity:?} on the GPU.");
    }
}

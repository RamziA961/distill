use bevy::{
    asset::RenderAssetUsages,
    image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat, encase::UniformBuffer},
};
use bevy_app_compute::prelude::AppComputeWorker;
use distill_core::SdfGrid;

use crate::{
    bvh::BvhData,
    gpu_types::GpuSdfGrid,
    voxelization::{
        SignedDistanceFieldData, VoxelizationData, VoxelizationState, VoxelizeTargetMarker,
        voxelization_worker::{SIZE, VoxelVariables, VoxelizationWorker},
    },
};

/// Voxels between the mesh's bounds and the grid's faces along the longest axis.
const GRID_MARGIN: u32 = 4;

#[allow(clippy::type_complexity)]
pub(super) fn queue_voxelization(
    mut commands: Commands,
    mesh_data: Query<(Entity, &BvhData), (With<VoxelizeTargetMarker>, Without<VoxelizationData>)>,
    mut worker: ResMut<AppComputeWorker<VoxelizationWorker>>,
) {
    if mesh_data.is_empty() {
        trace!("No meshes to voxelize.");
        return;
    }

    info!(
        mesh_count = mesh_data.iter().count(),
        "Starting voxelization queue."
    );

    if let Some((entity, BvhData(bvh))) = mesh_data.iter().next() {
        let grid = match SdfGrid::fit(&bvh.bounds(), SIZE, GRID_MARGIN) {
            Ok(grid) => grid,
            Err(error) => {
                error!("Cannot voxelize entity {entity:?}: {error}");
                commands.entity(entity).remove::<VoxelizeTargetMarker>();
                return;
            }
        };

        info!(
            n_triangles = bvh.triangles().len(),
            n_bvh_nodes = bvh.nodes().len(),
            "Uploading mesh {entity:?} to GPU."
        );

        worker.write_slice(VoxelVariables::Triangles.as_ref(), &bvh.gpu_triangles());
        worker.write_slice(VoxelVariables::BvhNodes.as_ref(), bvh.nodes());
        let mut uniform = UniformBuffer::new(Vec::<u8>::new());
        uniform
            .write(&GpuSdfGrid::from(grid))
            .expect("writing to a Vec cannot fail");
        worker.write_slice(VoxelVariables::Grid.as_ref(), uniform.as_ref());
        info!("Starting voxelization for entity {entity:?}.");

        commands.entity(entity).insert(VoxelizationData {
            state: VoxelizationState::InProgress,
            grid,
            data: None,
        });

        worker.execute();
    }
}

pub(super) fn extract_voxelization_data(
    mut images: ResMut<Assets<Image>>,
    worker: ResMut<AppComputeWorker<VoxelizationWorker>>,
    mut query: Query<(Entity, &mut VoxelizationData), With<VoxelizeTargetMarker>>,
) {
    if !worker.ready() {
        trace!("Worker is not ready!");
        return;
    }

    if !worker.is_changed() {
        info!("Worker has not changed. Skipping read.");
        return;
    }
    for (entity, mut voxel_data) in query.iter_mut() {
        if voxel_data.state != VoxelizationState::InProgress {
            continue;
        }

        info!("Reading voxelization results for entity {entity:?}.");

        let sdf_buffer = worker
            .read_raw(VoxelVariables::VoxelTexture.as_ref())
            .to_vec();

        let grid_size = voxel_data.grid.resolution;
        let extent = Extent3d {
            width: grid_size,
            height: grid_size,
            depth_or_array_layers: grid_size,
        };

        // Convert to GPU 3D texture
        let mut image = Image::new(
            extent,
            TextureDimension::D3,
            bytemuck::cast_slice(&sdf_buffer).to_vec(),
            TextureFormat::R32Float, // one channel, 32-bit float
            RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
        );

        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            ..default()
        });

        let handle = images.add(image);

        voxel_data.state = VoxelizationState::Computed;
        voxel_data.data = Some(SignedDistanceFieldData {
            signed_distance_field: handle,
        });
    }
}

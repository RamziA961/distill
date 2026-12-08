use crate::{
    gpu_types::GpuSdfGrid,
    voxelization::{
        VoxelizationData, VoxelizationState, VoxelizeTargetMarker, raymarch::RaymarchRenderTarget,
        raymarch_material::RaymarchMaterialExtension,
    },
};
use bevy::{
    light::NotShadowCaster,
    pbr::{ExtendedMaterial, wireframe::Wireframe},
    prelude::*,
};

type RaymarchMaterial = ExtendedMaterial<StandardMaterial, RaymarchMaterialExtension>;
type MovedTargets = (With<RaymarchRenderTarget>, Changed<GlobalTransform>);

pub(super) fn spawn_raymarch_render_targets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<RaymarchMaterial>>,
    voxel_query: Query<(Entity, &VoxelizationData), With<VoxelizeTargetMarker>>,
    existing_targets: Query<&RaymarchRenderTarget>,
) {
    for (entity, voxel_data) in voxel_query.iter() {
        // Only spawn for meshes that have finished voxelization
        if voxel_data.state != VoxelizationState::Computed {
            continue;
        }

        // Skip if we already spawned a render target for this mesh
        if existing_targets.iter().any(|t| t.source_entity == entity) {
            continue;
        }

        let Some(voxel_info) = &voxel_data.data else {
            error!(
                "VoxelizationData for entity {:?} is in Computed state but has no SignedDistanceFieldData!",
                entity
            );
            continue;
        };

        let grid_bounds = voxel_data.grid.bounds();
        // Shown beside the source mesh for comparison.
        let transform = Transform::from_xyz(0.0, 0.0, 6.0);
        let world_from_local = transform.to_matrix();

        commands.spawn((
            RaymarchRenderTarget {
                source_entity: entity,
            },
            Mesh3d(meshes.add(Cuboid::from_corners(grid_bounds.min, grid_bounds.max))),
            MeshMaterial3d(materials.add(ExtendedMaterial {
                base: StandardMaterial {
                    base_color: Color::linear_rgba(0.0, 1.0, 0.0, 1.0),
                    ..Default::default()
                },
                extension: RaymarchMaterialExtension {
                    sdf_texture: voxel_info.signed_distance_field.clone(),
                    grid: GpuSdfGrid::from(voxel_data.grid),
                    local_from_world: world_from_local.inverse(),
                    world_from_local,
                },
            })),
            transform,
            // The cuboid only bounds the surface; its own shadow would be a box.
            NotShadowCaster,
            Wireframe,
        ));
    }
}

/// Keeps each target's matrices in step with where it is drawn. Runs only for targets
/// that moved, so materials are not rewritten every frame.
pub(super) fn update_raymarch_transforms(
    mut materials: ResMut<Assets<RaymarchMaterial>>,
    targets: Query<(&MeshMaterial3d<RaymarchMaterial>, &GlobalTransform), MovedTargets>,
) {
    for (material_handle, transform) in targets.iter() {
        if let Some(material) = materials.get_mut(material_handle) {
            let world_from_local = transform.to_matrix();
            material.extension.world_from_local = world_from_local;
            material.extension.local_from_world = world_from_local.inverse();
        }
    }
}

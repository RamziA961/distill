use crate::{
    gpu_types::GpuSdfGrid,
    preview::{RaymarchMaterial, RaymarchMaterialExtension, RaymarchRenderTarget},
    sdf::SdfData,
};
use bevy::{
    light::NotShadowCaster,
    pbr::{ExtendedMaterial, wireframe::Wireframe},
    prelude::*,
};

type MovedTargets = (With<RaymarchRenderTarget>, Changed<GlobalTransform>);

pub(super) fn spawn_raymarch_render_targets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<RaymarchMaterial>>,
    sdfs: Query<(Entity, &SdfData)>,
    existing_targets: Query<&RaymarchRenderTarget>,
) {
    for (entity, sdf) in sdfs.iter() {
        if !sdf.is_computed() {
            continue;
        }

        // Skip if we already spawned a render target for this mesh.
        if existing_targets.iter().any(|t| t.source_entity == entity) {
            continue;
        }

        let grid_bounds = sdf.grid.bounds();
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
                    sdf_texture: sdf.preview.clone(),
                    grid: GpuSdfGrid::from(sdf.grid),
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
        if let Some(mut material) = materials.get_mut(material_handle) {
            let world_from_local = transform.to_matrix();
            material.extension.world_from_local = world_from_local;
            material.extension.local_from_world = world_from_local.inverse();
        }
    }
}

/// Keeps each target drawing what its entity's preview shows, as steps are chosen or the
/// pipeline changes.
pub(super) fn update_raymarch_textures(
    mut materials: ResMut<Assets<RaymarchMaterial>>,
    targets: Query<(&RaymarchRenderTarget, &MeshMaterial3d<RaymarchMaterial>)>,
    sdfs: Query<&SdfData, Changed<SdfData>>,
) {
    for (target, material_handle) in targets.iter() {
        let Ok(sdf) = sdfs.get(target.source_entity) else {
            continue;
        };
        let Some(material) = materials.get(material_handle) else {
            continue;
        };
        if material.extension.sdf_texture != sdf.preview
            && let Some(mut material) = materials.get_mut(material_handle)
        {
            material.extension.sdf_texture = sdf.preview.clone();
        }
    }
}

use crate::{
    gpu_types::GpuSdfGrid,
    preview::{
        PreviewView, RaymarchMaterial, RaymarchMaterialExtension, RaymarchRenderTarget,
        SectionView, THIN_WALL_DEFAULT_VOXELS, ThinWalls, raymarch_material::GpuSection,
    },
    sdf::SdfData,
};
use bevy::{
    light::NotShadowCaster,
    pbr::{ExtendedMaterial, wireframe::Wireframe},
    prelude::*,
};

/// How far the preview sits from its mesh, in widths of the mesh's grid.
const BESIDE: f32 = 1.1;

type MovedTargets = (With<RaymarchRenderTarget>, Changed<GlobalTransform>);

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_raymarch_render_targets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<RaymarchMaterial>>,
    sdfs: Query<(Entity, &SdfData)>,
    existing_targets: Query<&RaymarchRenderTarget>,
    view: Res<PreviewView>,
    section: Res<SectionView>,
    thin: Res<ThinWalls>,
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
        // Shown beside the source mesh for comparison, as a child so it moves, turns and
        // scales with the mesh and goes when it does. The grid's longest side away along +Z,
        // so the two never overlap, nor hide each other however thin the grid is in Z. The
        // matrices are set again once the transform propagates.
        let transform =
            Transform::from_translation(Vec3::Z * sdf.grid.extent().max_element() * BESIDE);
        let world_from_local = transform.to_matrix();

        commands.spawn((
            ChildOf(entity),
            RaymarchRenderTarget {
                source_entity: entity,
            },
            // A `Cuboid` is centred on the origin, so it is moved onto the grid.
            Mesh3d(
                meshes.add(
                    Mesh::from(Cuboid::from_corners(grid_bounds.min, grid_bounds.max))
                        .translated_by(grid_bounds.center()),
                ),
            ),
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
                    view: view.shader_value(),
                    section: GpuSection::from(*section),
                    thin_wall: thin.threshold.unwrap_or(0.0),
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

/// Shows every preview the way [`PreviewView`], [`SectionView`] and [`ThinWalls`] now say.
pub(super) fn update_raymarch_settings(
    view: Res<PreviewView>,
    section: Res<SectionView>,
    thin: Res<ThinWalls>,
    mut materials: ResMut<Assets<RaymarchMaterial>>,
    targets: Query<&MeshMaterial3d<RaymarchMaterial>, With<RaymarchRenderTarget>>,
) {
    let view = view.shader_value();
    let section = GpuSection::from(*section);
    let thin_wall = thin.threshold.unwrap_or(0.0);
    for handle in targets.iter() {
        if let Some(mut material) = materials.get_mut(handle) {
            material.extension.view = view;
            material.extension.section = section;
            material.extension.thin_wall = thin_wall;
        }
    }
}

/// Sets the thin-wall threshold to [`THIN_WALL_DEFAULT_VOXELS`] voxels of a model that
/// opens, as each model has its own units.
pub(super) fn reset_thin_walls(
    opened: Query<&SdfData, Added<SdfData>>,
    mut thin: ResMut<ThinWalls>,
) {
    if let Some(sdf) = opened.iter().next() {
        thin.threshold = Some(sdf.grid.voxel_size * THIN_WALL_DEFAULT_VOXELS);
    }
}

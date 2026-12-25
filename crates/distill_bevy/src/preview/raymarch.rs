//! Each preview: the box over its grid that the raymarcher draws in, spawned once its field
//! is computed and kept in step with the field, the model and the view.

use crate::{
    gpu_types::GpuSdfGrid,
    preview::{
        PreviewView, RaymarchMaterial, RaymarchMaterialExtension, SectionView, SurfaceColor,
        THIN_WALL_DEFAULT_VOXELS, ThinWalls, march_steepness, raymarch_material::GpuSection,
    },
    sdf::SdfData,
};
use bevy::{
    ecs::system::SystemParam,
    light::NotShadowCaster,
    pbr::{ExtendedMaterial, wireframe::Wireframe},
    prelude::*,
};
use distill_core::SdfGrid;

/// What draws a model's preview.
#[derive(Debug, Clone, Copy, Component)]
pub struct RaymarchRenderTarget {
    /// The model it draws.
    pub source_entity: Entity,
}

/// The outline of the box a preview draws in: a child of it, so that a camera can leave it
/// out. It has no material, so only an app that draws wireframes shows it.
#[derive(Debug, Component)]
pub(super) struct GridOutline;

type Outlines = (With<GridOutline>, Without<RaymarchRenderTarget>);
type MovedTargets = (With<RaymarchRenderTarget>, Changed<GlobalTransform>);

/// The box a preview of `grid` draws in: the grid's bounds, in the mesh's space.
fn grid_box(grid: &SdfGrid) -> Mesh {
    let bounds = grid.bounds();
    // A `Cuboid` is centred on the origin, so it is moved onto the grid.
    Mesh::from(Cuboid::from_corners(bounds.min, bounds.max)).translated_by(bounds.center())
}

/// How the preview draws a model.
#[derive(SystemParam)]
pub(super) struct Look<'w> {
    view: Res<'w, PreviewView>,
    section: Res<'w, SectionView>,
    thin: Res<'w, ThinWalls>,
    color: Res<'w, SurfaceColor>,
}

impl Look<'_> {
    /// What draws `sdf`'s preview so, at `world_from_local`.
    fn material(&self, sdf: &SdfData, world_from_local: Mat4) -> RaymarchMaterial {
        ExtendedMaterial {
            base: StandardMaterial {
                base_color: self.color.0,
                ..default()
            },
            extension: RaymarchMaterialExtension {
                field: sdf.preview_field(),
                grid: GpuSdfGrid::from(sdf.grid),
                local_from_world: world_from_local.inverse(),
                world_from_local,
                view: self.view.shader_value(),
                section: GpuSection::from(*self.section),
                thin_wall: self.thin.threshold.unwrap_or(0.0),
                steepness: march_steepness(sdf.preview_steepness),
            },
        }
    }
}

/// Spawns what draws the preview of each SDF, once it is computed.
pub(super) fn spawn_raymarch_render_targets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<RaymarchMaterial>>,
    sdfs: Query<(Entity, &SdfData)>,
    existing_targets: Query<&RaymarchRenderTarget>,
    look: Look,
) {
    for (entity, sdf) in sdfs.iter() {
        if !sdf.is_computed() {
            continue;
        }

        // Skip if we already spawned a render target for this mesh.
        if existing_targets.iter().any(|t| t.source_entity == entity) {
            continue;
        }

        // Drawn where the mesh is, as a child so it moves, turns and scales with it and
        // goes when it does, and however the grid around it changes. The matrices are set
        // again once the transform propagates.
        let transform = Transform::IDENTITY;
        let grid_box = meshes.add(grid_box(&sdf.grid));
        commands.spawn((
            ChildOf(entity),
            RaymarchRenderTarget {
                source_entity: entity,
            },
            Mesh3d(grid_box.clone()),
            MeshMaterial3d(materials.add(look.material(sdf, transform.to_matrix()))),
            transform,
            // Shown even where the mesh it stands in for is hidden.
            Visibility::Visible,
            // The cuboid only bounds the surface; its own shadow would be a box.
            NotShadowCaster,
            children![(GridOutline, Mesh3d(grid_box), NotShadowCaster, Wireframe)],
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
/// pipeline changes, and on the grid it is on, which changes with the room its steps need.
pub(super) fn update_raymarch_textures(
    mut materials: ResMut<Assets<RaymarchMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut targets: Query<(
        &RaymarchRenderTarget,
        &MeshMaterial3d<RaymarchMaterial>,
        &mut Mesh3d,
    )>,
    sdfs: Query<&SdfData, Changed<SdfData>>,
) {
    for (target, material_handle, mut mesh) in targets.iter_mut() {
        let Ok(sdf) = sdfs.get(target.source_entity) else {
            continue;
        };
        let Some(material) = materials.get(material_handle) else {
            continue;
        };
        let grid = GpuSdfGrid::from(sdf.grid);
        let moved = material.extension.grid != grid;
        let steepness = march_steepness(sdf.preview_steepness);
        let field = sdf.preview_field();
        if (material.extension.field != field || moved || material.extension.steepness != steepness)
            && let Some(mut material) = materials.get_mut(material_handle)
        {
            material.extension.field = field;
            material.extension.grid = grid;
            material.extension.steepness = steepness;
        }
        if moved {
            mesh.0 = meshes.add(grid_box(&sdf.grid));
        }
    }
}

/// Keeps each outline around the grid its preview is on.
pub(super) fn update_grid_outlines(
    targets: Query<&Mesh3d, (With<RaymarchRenderTarget>, Changed<Mesh3d>)>,
    mut outlines: Query<(&ChildOf, &mut Mesh3d), Outlines>,
) {
    for (preview, mut mesh) in &mut outlines {
        if let Ok(grid_box) = targets.get(preview.parent()) {
            *mesh = grid_box.clone();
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

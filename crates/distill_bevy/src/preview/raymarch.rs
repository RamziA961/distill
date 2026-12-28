//! The previews. Each is a box over a grid, in which the raymarcher draws. It is spawned once
//! the entity's field has been computed, and then follows the field, the model and the view.

use crate::{
    preview::gpu_types::GpuSdfGrid,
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

/// Marks the box in which the preview of a model is drawn. One is spawned once the model has a
/// field, and then follows it.
#[derive(Debug, Clone, Copy, Component)]
pub struct RaymarchRenderTarget {
    /// The model that this draws.
    pub source_entity: Entity,
}

/// The outline of the box in which a preview is drawn. It is a child of the preview, so that a
/// camera can leave it out. It has no material, so it is only visible in an app that draws
/// wireframes.
#[derive(Debug, Component)]
pub(super) struct GridOutline;

type Outlines = (With<GridOutline>, Without<RaymarchRenderTarget>);
type MovedTargets = (With<RaymarchRenderTarget>, Changed<GlobalTransform>);

/// The box in which the preview of `grid` is drawn: the grid's bounds, in the mesh's space.
fn grid_box(grid: &SdfGrid) -> Mesh {
    let bounds = grid.bounds();
    // A `Cuboid` is centred on the origin, so move it onto the grid.
    Mesh::from(Cuboid::from_corners(bounds.min, bounds.max))
        .translated_by(bounds.center())
        // The preview has no textures, so it needs no texture coordinates. With them, Bevy's shader
        // contains code that Safari cannot compile, and the app would stop there. See
        // <https://github.com/bevyengine/bevy/issues/26378>.
        .with_removed_attribute(Mesh::ATTRIBUTE_UV_0)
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
    /// The material that draws the preview of `sdf` with these settings, at `world_from_local`.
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

/// Spawns the preview of each SDF, once it has been computed.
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

        // Skip the entity if it already has a render target.
        if existing_targets.iter().any(|t| t.source_entity == entity) {
            continue;
        }

        // The preview is a child of the mesh, so it moves, turns and scales with it, and is
        // removed with it. This holds however the grid around the mesh changes. The matrices are
        // set again once the transform has propagated.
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
            // Show it even if the mesh that it replaces is hidden.
            Visibility::Visible,
            // The box only surrounds the surface. If it cast a shadow, that would be the shadow
            // of a box.
            NotShadowCaster,
            children![(GridOutline, Mesh3d(grid_box), NotShadowCaster, Wireframe)],
        ));
    }
}

/// Keeps the matrices of each target up to date with where it is drawn. This only runs for
/// targets that moved, so that materials are not written every frame.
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

/// Keeps each target up to date with the field that its entity's preview shows, when another
/// step is chosen or the pipeline changes. Also keeps it on the right grid, which changes with
/// the room that the steps need.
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

/// Keeps each outline around the grid of its preview.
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

/// Shows every preview as [`PreviewView`], [`SectionView`] and [`ThinWalls`] now say.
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

/// Sets the threshold for thin walls when a model opens, to [`THIN_WALL_DEFAULT_VOXELS`] of the
/// model's voxels, because every model has its own units.
pub(super) fn reset_thin_walls(
    opened: Query<&SdfData, Added<SdfData>>,
    mut thin: ResMut<ThinWalls>,
) {
    if let Some(sdf) = opened.iter().next() {
        thin.threshold = Some(sdf.grid.voxel_size * THIN_WALL_DEFAULT_VOXELS);
    }
}

#[cfg(test)]
mod tests {
    use distill_core::Aabb;

    use super::*;

    /// Safari cannot compile the shader that Bevy uses for a mesh with texture coordinates.
    #[test]
    fn the_box_has_no_texture_coordinates() {
        let bounds = Aabb {
            min: Vec3::NEG_ONE,
            max: Vec3::ONE,
        };
        let grid = SdfGrid::fit(&bounds, 32, 2).unwrap();
        assert!(!grid_box(&grid).contains_attribute(Mesh::ATTRIBUTE_UV_0));
    }
}

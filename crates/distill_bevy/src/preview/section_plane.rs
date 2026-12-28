//! The section plane: a square across each preview's grid, placed by [`SectionView`], which
//! shows the field that it crosses. The raymarcher only cuts the model away. This draws the cut
//! itself.

use bevy::{
    light::NotShadowCaster,
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};
use distill_core::SdfGrid;

use super::field_binding::{FieldBinding, field_material};
use crate::{
    preview::gpu_types::GpuSdfGrid,
    preview::{RaymarchRenderTarget, SectionView},
    sdf::SdfData,
};

/// The section plane of a single preview's grid. It is a child of the preview's
/// [`RaymarchRenderTarget`]. Its transform, in the grid's space, follows [`SectionView`].
#[derive(Component, Clone, Copy, Debug)]
pub struct SectionPlane {
    /// The entity whose field the plane shows.
    pub source_entity: Entity,
    /// The grid that the plane spans.
    pub grid: SdfGrid,
}

impl SectionPlane {
    /// Where [`SectionView`] puts this plane, in the grid's space. The mesh is a 1 × 1 rectangle
    /// that faces +Z. It is turned to face the side that is cut away, and scaled to the length
    /// of the grid's diagonal, so that it covers any cross-section. Its shader only draws the
    /// part inside the grid.
    pub fn transform(&self, section: &SectionView) -> Transform {
        let reach = self.grid.extent().length();
        Transform {
            translation: section.point(&self.grid),
            rotation: Quat::from_rotation_arc(Vec3::Z, section.cut_normal()),
            scale: Vec3::new(reach, reach, 1.0),
        }
    }
}

/// Draws the field where the plane crosses the grid. It is opaque inside the solid, and partly
/// transparent outside.
#[derive(Asset, Clone, Debug, TypePath)]
pub struct SectionPlaneMaterial {
    /// The sparse field, bound in the same way as for the raymarcher.
    pub field: FieldBinding,

    pub grid: GpuSdfGrid,

    /// Converts world space to the grid's space. This is the inverse of the preview's transform.
    pub local_from_world: Mat4,
}

/// The section plane's bindings, except its field's.
#[derive(AsBindGroup)]
#[doc(hidden)]
pub struct SectionPlaneValues {
    #[uniform(102)]
    grid: GpuSdfGrid,
    #[uniform(103)]
    local_from_world: Mat4,
}

impl SectionPlaneMaterial {
    fn values(&self) -> SectionPlaneValues {
        SectionPlaneValues {
            grid: self.grid,
            local_from_world: self.local_from_world,
        }
    }
}

field_material!(SectionPlaneMaterial, values: SectionPlaneValues);

impl Material for SectionPlaneMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://distill_bevy/shaders/section_plane.frag.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // The plane is visible from both sides.
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

fn visibility(section: &SectionView) -> Visibility {
    if section.enabled {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    }
}

/// Gives each new preview its section plane.
pub(super) fn spawn_section_planes(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SectionPlaneMaterial>>,
    targets: Query<(Entity, &RaymarchRenderTarget, &Transform), Added<RaymarchRenderTarget>>,
    sdfs: Query<&SdfData>,
    section: Res<SectionView>,
) {
    for (target_entity, target, target_transform) in targets.iter() {
        let Ok(sdf) = sdfs.get(target.source_entity) else {
            continue;
        };
        let plane = SectionPlane {
            source_entity: target.source_entity,
            grid: sdf.grid,
        };
        commands.spawn((
            ChildOf(target_entity),
            plane,
            Mesh3d(meshes.add(Rectangle::new(1.0, 1.0))),
            MeshMaterial3d(materials.add(SectionPlaneMaterial {
                field: sdf.preview_field(),
                grid: GpuSdfGrid::from(sdf.grid),
                // This is set again once the transform has propagated.
                local_from_world: target_transform.to_matrix().inverse(),
            })),
            plane.transform(&section),
            visibility(&section),
            NotShadowCaster,
        ));
    }
}

/// Puts every plane where [`SectionView`] now says, and shows or hides it.
pub(super) fn update_section_planes(
    section: Res<SectionView>,
    mut planes: Query<(&SectionPlane, &mut Transform, &mut Visibility)>,
) {
    for (plane, mut transform, mut shown) in planes.iter_mut() {
        transform.set_if_neq(plane.transform(&section));
        shown.set_if_neq(visibility(&section));
    }
}

/// Keeps each plane up to date with the field that its preview draws, and with that field's
/// grid.
pub(super) fn update_section_plane_textures(
    mut materials: ResMut<Assets<SectionPlaneMaterial>>,
    mut planes: Query<(
        &mut SectionPlane,
        &MeshMaterial3d<SectionPlaneMaterial>,
        &mut Transform,
    )>,
    sdfs: Query<&SdfData, Changed<SdfData>>,
    section: Res<SectionView>,
) {
    for (mut plane, handle, mut transform) in planes.iter_mut() {
        let Ok(sdf) = sdfs.get(plane.source_entity) else {
            continue;
        };
        let moved = plane.grid != sdf.grid;
        if materials
            .get(handle)
            .is_some_and(|material| material.field != sdf.preview_field() || moved)
            && let Some(mut material) = materials.get_mut(handle)
        {
            material.field = sdf.preview_field();
            material.grid = GpuSdfGrid::from(sdf.grid);
        }
        if moved {
            plane.grid = sdf.grid;
            *transform = plane.transform(&section);
        }
    }
}

/// Keeps each plane's conversion to the grid's space up to date with its preview. This only runs
/// for previews that moved.
pub(super) fn update_section_plane_transforms(
    mut materials: ResMut<Assets<SectionPlaneMaterial>>,
    planes: Query<(&ChildOf, &MeshMaterial3d<SectionPlaneMaterial>), With<SectionPlane>>,
    targets: Query<&GlobalTransform, (With<RaymarchRenderTarget>, Changed<GlobalTransform>)>,
) {
    for (child_of, handle) in planes.iter() {
        if let Ok(transform) = targets.get(child_of.parent())
            && let Some(mut material) = materials.get_mut(handle)
        {
            material.local_from_world = transform.to_matrix().inverse();
        }
    }
}

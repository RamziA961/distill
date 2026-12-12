//! The section plane: a square over each preview's grid where [`SectionView`] puts it,
//! showing the field it crosses. The raymarcher only cuts the model away; this draws the cut.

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

use crate::{
    gpu_types::GpuSdfGrid,
    preview::{RaymarchRenderTarget, SectionView},
    sdf::SdfData,
};

/// The section plane over one preview's grid, a child of its [`RaymarchRenderTarget`]. Its
/// transform, in the grid's space, follows [`SectionView`].
#[derive(Component, Clone, Copy, Debug)]
pub struct SectionPlane {
    /// The entity whose field the plane shows.
    pub source_entity: Entity,
    /// The grid the plane spans.
    pub grid: SdfGrid,
}

impl SectionPlane {
    /// Where [`SectionView`] puts this plane, in the grid's space: a 1 × 1 rectangle facing
    /// +Z, turned to face the side cut away and stretched over the grid's widest cross
    /// section, the grid's diagonal across. Its shader draws only the part inside the grid.
    pub fn transform(&self, section: &SectionView) -> Transform {
        let reach = self.grid.extent().length();
        Transform {
            translation: section.point(&self.grid),
            rotation: Quat::from_rotation_arc(Vec3::Z, section.cut_normal()),
            scale: Vec3::new(reach, reach, 1.0),
        }
    }
}

/// Draws the field where the plane crosses the grid: opaque inside the solid, partly see-through
/// outside it.
#[derive(Asset, Clone, Debug, AsBindGroup, TypePath)]
pub struct SectionPlaneMaterial {
    /// The field's values, bound as the raymarcher binds them.
    #[texture(100, dimension = "3d")]
    #[sampler(101)]
    pub sdf_texture: Handle<Image>,

    #[uniform(102)]
    pub grid: GpuSdfGrid,

    /// Maps world space to the grid's space: the inverse of the preview's transform.
    #[uniform(103)]
    pub local_from_world: Mat4,
}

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
        // Seen from either side.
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
                sdf_texture: sdf.preview.clone(),
                grid: GpuSdfGrid::from(sdf.grid),
                // Set again once the transform propagates.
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

/// Keeps each plane showing the field its preview draws, over the grid it is on.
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
            .is_some_and(|material| material.sdf_texture != sdf.preview || moved)
            && let Some(mut material) = materials.get_mut(handle)
        {
            material.sdf_texture = sdf.preview.clone();
            material.grid = GpuSdfGrid::from(sdf.grid);
        }
        if moved {
            plane.grid = sdf.grid;
            *transform = plane.transform(&section);
        }
    }
}

/// Keeps each plane's map into the grid's space in step with its preview. Runs only for
/// previews that moved.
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

use bevy::{asset::embedded_asset, pbr::ExtendedMaterial, prelude::*};

use crate::voxelization::raymarch_material::RaymarchMaterialExtension;

mod gpu_voxelize;
pub mod raymarch;
pub mod raymarch_material;
mod raymarch_systems;

pub use gpu_voxelize::VoxelizationData;

/// The material that draws an SDF by raymarching it.
pub type RaymarchMaterial = ExtendedMaterial<StandardMaterial, RaymarchMaterialExtension>;

/// Computes an SDF on the GPU for every mesh marked with [`VoxelizeTargetMarker`] once it
/// has a BVH, and draws it with the raymarcher beside the mesh.
pub struct VoxelizationPlugin;

impl Plugin for VoxelizationPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library(app);
        embedded_asset!(app, "shaders/raymarcher.frag.wesl");
        app.add_plugins((
            gpu_voxelize::GpuVoxelizePlugin,
            MaterialPlugin::<RaymarchMaterial>::default(),
        ));

        app.add_systems(Update, raymarch_systems::spawn_raymarch_render_targets);
        app.add_systems(
            PostUpdate,
            raymarch_systems::update_raymarch_transforms.after(TransformSystems::Propagate),
        );
    }
}

/// Marks an entity whose mesh should get an SDF. It also needs a [`crate::BvhTargetMarker`].
#[derive(Debug, Clone, Component)]
pub struct VoxelizeTargetMarker;

/// Keeps distill_gpu's shared WESL modules loaded, so `import distill::...` resolves in
/// the raymarcher and in any other shader the app loads.
#[derive(Resource)]
struct ShaderLibrary(#[allow(dead_code)] Vec<Handle<Shader>>);

fn load_shader_library(app: &mut App) {
    let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
    let handles = distill_gpu::shaders::LIBRARY
        .iter()
        .map(|file| shaders.add(Shader::from_wesl(file.source, file.embedded_path())))
        .collect();
    app.insert_resource(ShaderLibrary(handles));
}

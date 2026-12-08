use crate::voxelization::{raymarch_material::RaymarchMaterialExtension, snapshot::SnapshotType};
use bevy::{pbr::ExtendedMaterial, prelude::*};

mod export;
mod gpu_voxelize;
pub(crate) mod raymarch;
pub mod raymarch_material;
mod raymarch_systems;
mod snapshot;

pub use gpu_voxelize::VoxelizationData;

pub struct VoxelizationPlugin;

impl Plugin for VoxelizationPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library(app);
        app.add_plugins((
            gpu_voxelize::GpuVoxelizePlugin,
            MaterialPlugin::<ExtendedMaterial<StandardMaterial, RaymarchMaterialExtension>>::default(),
        ));

        app.add_systems(Update, raymarch_systems::spawn_raymarch_render_targets);
        app.add_systems(
            PostUpdate,
            raymarch_systems::update_raymarch_transforms.after(TransformSystems::Propagate),
        );

        app.init_state::<SnapshotType>();
        app.add_systems(
            Update,
            (
                snapshot::snapshotter,
                snapshot::cycle_snapshot_type,
                export::export_meshes,
            ),
        );
    }
}

#[derive(Debug, Clone, Component)]
pub struct VoxelizeTargetMarker;

/// The folder snapshots and exports are written to, created if missing.
fn output_dir() -> std::io::Result<std::path::PathBuf> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("temp");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Keeps distill_gpu's shared WESL modules loaded, so `import distill::...` resolves in
/// this app's shaders.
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

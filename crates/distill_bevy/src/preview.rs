//! The raymarched preview: each entity's SDF drawn by sphere tracing it inside a cuboid
//! over its grid, beside the mesh.

use bevy::{asset::embedded_asset, pbr::ExtendedMaterial, prelude::*};

mod raymarch;
mod raymarch_material;
mod raymarch_systems;

pub use raymarch::RaymarchRenderTarget;
pub use raymarch_material::{PreviewView, RaymarchMaterialExtension, STEP_COUNT_SCALE};

/// The material that draws an SDF by raymarching it.
pub type RaymarchMaterial = ExtendedMaterial<StandardMaterial, RaymarchMaterialExtension>;

/// Draws every computed [`crate::SdfData`] with the raymarcher.
pub struct PreviewPlugin;

impl Plugin for PreviewPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library(app);
        embedded_asset!(app, "shaders/raymarcher.frag.wesl");
        app.add_plugins(MaterialPlugin::<RaymarchMaterial>::default())
            .init_resource::<PreviewView>();

        app.add_systems(
            Update,
            (
                raymarch_systems::spawn_raymarch_render_targets,
                raymarch_systems::update_raymarch_textures,
                raymarch_systems::update_raymarch_view.run_if(resource_changed::<PreviewView>),
            ),
        );
        app.add_systems(
            PostUpdate,
            raymarch_systems::update_raymarch_transforms.after(TransformSystems::Propagate),
        );
    }
}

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

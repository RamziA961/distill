//! The background, which is a soft gradient from the top of the 3D view to the bottom.

use bevy::{
    asset::embedded_asset, camera::visibility::NoFrustumCulling, light::NotShadowCaster,
    prelude::*, render::render_resource::AsBindGroup, shader::ShaderRef,
};

/// The colours of the gradient. The lower one is darker, because the key is written on top of
/// it.
const TOP: Srgba = Srgba::rgb(0.27, 0.29, 0.33);
const BOTTOM: Srgba = Srgba::rgb(0.11, 0.115, 0.13);

/// Fills the view behind everything else.
#[derive(Asset, AsBindGroup, Clone, Debug, TypePath)]
struct BackgroundMaterial {
    /// The colours at the top and the bottom, in sRGB, because equal steps in sRGB look equal.
    #[uniform(0)]
    top: Vec4,
    #[uniform(1)]
    bottom: Vec4,
}

impl Material for BackgroundMaterial {
    fn vertex_shader() -> ShaderRef {
        "embedded://distill/view/scene/background.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://distill/view/scene/background.wesl".into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "background.wesl");
    app.add_plugins(MaterialPlugin::<BackgroundMaterial>::default())
        .add_systems(Startup, spawn);
}

fn spawn(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<BackgroundMaterial>>,
) {
    commands.spawn((
        // The corners of this rectangle are always at those of the view, wherever the camera is.
        Mesh3d(meshes.add(Rectangle::new(2.0, 2.0))),
        MeshMaterial3d(materials.add(BackgroundMaterial {
            top: TOP.to_vec4(),
            bottom: BOTTOM.to_vec4(),
        })),
        NoFrustumCulling,
        NotShadowCaster,
    ));
}

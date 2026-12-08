use crate::{
    camera::{
        configuration::CameraConfiguration, marker::CameraMarkerPrimary, plugin::CameraPlugin,
    },
    output::OutputPlugin,
};
use bevy::{pbr::wireframe::Wireframe, prelude::*};
use bevy_obj::ObjPlugin;
use distill_bevy::{BvhTargetMarker, DistillPlugins, SdfScript, VoxelizeTargetMarker};

mod camera;
mod editor;
mod output;
pub(crate) mod utils;
mod window;

fn main() {
    let mut app = App::new();
    app.add_plugins((DefaultPlugins, ObjPlugin));

    #[cfg(feature = "distill-dev")]
    {
        use bevy::dev_tools::fps_overlay::FpsOverlayPlugin;
        use bevy::pbr::wireframe::{WireframeConfig, WireframePlugin};
        app.add_plugins((WireframePlugin::default(), FpsOverlayPlugin::default()));

        app.insert_resource(WireframeConfig {
            global: false,
            default_color: Color::BLACK,
            ..default()
        });

        app.add_systems(Update, debug_gyzmos);
    }

    app.add_plugins(CameraPlugin::<CameraMarkerPrimary> {
        configuration: CameraConfiguration::<CameraMarkerPrimary>::default(),
    });
    app.add_plugins((DistillPlugins, OutputPlugin, editor::EditorPlugin));

    app.add_systems(Startup, (camera_system, light_system));

    // window and cursor controls
    app.add_systems(Startup, (window::grab_cursor, window::hide_cursor));
    app.add_systems(Update, window::toggle_cursor);

    app.add_systems(PostStartup, spawn_target_mesh_obj);

    app.run();
}

fn camera_system(mut commands: Commands) {
    let _camera = commands.spawn((
        Camera3d::default(),
        CameraMarkerPrimary,
        Transform::from_xyz(-10.0, 5.0, 0.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    // Overlays such as the FPS counter go in the 3D view, beside a docked editor rather
    // than under it on the editor's camera.
    #[cfg(feature = "distill-dev")]
    {
        let mut camera = _camera;
        camera.insert(bevy::ui::IsDefaultUiCamera);
    }
}

fn light_system(mut commands: Commands) {
    commands.spawn((PointLight::default(), Transform::from_xyz(0.0, 10.0, 0.0)));
}

#[cfg(feature = "distill-dev")]
fn debug_gyzmos(mut gizmos: Gizmos) {
    gizmos.axes(Transform::IDENTITY, 3.0);
}

/// The script the model starts with; the editor panel picks others.
const SCRIPT: &str = "scripts/offset.distill.wesl";

fn spawn_target_mesh_obj(
    mut commands: Commands,
    mut materials: ResMut<Assets<StandardMaterial>>,
    asset_server: Res<AssetServer>,
) {
    let mesh_handle = asset_server.load::<Mesh>("models/cow.obj");

    commands.spawn((
        VoxelizeTargetMarker,
        SdfScript::new(asset_server.load(SCRIPT)),
        BvhTargetMarker,
        Wireframe,
        Mesh3d(mesh_handle),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::linear_rgba(1.0, 0.0, 0.0, 1.0),
            ..default()
        })),
        Transform::from_matrix(Mat4::from_scale_rotation_translation(
            Vec3::splat(1.0),
            Quat::IDENTITY,
            Vec3::new(0.0, 0.0, -3.0),
        )),
    ));
}

//! The app: its plugins, window, camera and lights, and the modules that hold the open
//! object, the editor, exports and the control server.

use crate::{
    camera::{
        configuration::CameraConfiguration, marker::CameraMarkerPrimary, orbit::OrbitCamera,
        plugin::CameraPlugin,
    },
    output::OutputPlugin,
};
use bevy::prelude::*;
use distill_bevy::DistillPlugins;

mod camera;
mod command;
mod editor;
mod keymap;
mod object;
mod output;
#[cfg(feature = "remote")]
mod remote;
pub(crate) mod utils;

fn main() {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            present_mode: present_mode(),
            ..default()
        }),
        // Closing the window asks about unsaved changes first; see `object`.
        close_when_requested: false,
        ..default()
    }));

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
    app.add_plugins((
        DistillPlugins,
        command::CommandPlugin,
        OutputPlugin,
        editor::EditorPlugin,
        keymap::KeymapPlugin,
        object::ObjectPlugin,
    ));

    #[cfg(feature = "remote")]
    app.add_plugins(remote::DistillRemotePlugin);

    app.add_systems(Startup, (camera_system, light_system));

    app.run();
}

/// Frames wait for the display's refresh, unless `DISTILL_NO_VSYNC` is set: then they are
/// drawn as fast as they can be, so the frame time shows what drawing really costs.
fn present_mode() -> bevy::window::PresentMode {
    if std::env::var_os("DISTILL_NO_VSYNC").is_some() {
        bevy::window::PresentMode::AutoNoVsync
    } else {
        bevy::window::PresentMode::AutoVsync
    }
}

/// The camera starts on the -X side, looking at the origin, between the model and its
/// preview.
fn camera_system(mut commands: Commands) {
    let orbit = OrbitCamera::looking_from(Vec3::new(-10.0, 5.0, 0.0), Vec3::ZERO);
    let _camera = commands.spawn((
        Camera3d::default(),
        CameraMarkerPrimary,
        orbit,
        orbit.transform(),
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

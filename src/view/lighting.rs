//! The lights on the model. There are three, as in a photo studio. They shine from directions
//! and not from points, so a model of any size is lit in the same way. Normally they stay in
//! place in the scene, and light the front of the model the most. If [`CameraLight`] is on, they
//! follow the camera.

use bevy::prelude::*;

use crate::view::camera::MainCamera;

/// Whether the lights of the scene follow the camera of the 3D view, so that whatever it looks
/// at is well lit.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CameraLight(pub bool);

/// One of the scene's lights.
#[derive(Component)]
struct SceneLight;

/// Lights the scene according to [`CameraLight`].
pub struct LightingPlugin;

impl Plugin for LightingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CameraLight>()
            .add_systems(Startup, spawn_lights)
            .add_systems(
                Update,
                follow_camera.run_if(resource_exists_and_changed::<CameraLight>),
            );
    }
}

fn spawn_lights(mut commands: Commands) {
    for light in studio() {
        commands.spawn((SceneLight, light));
    }
}

/// Attaches the lights of the scene to the camera, or puts them back to light the front of the
/// model.
fn follow_camera(
    mut commands: Commands,
    camera_light: Res<CameraLight>,
    camera: Single<Entity, With<MainCamera>>,
    lights: Query<Entity, With<SceneLight>>,
) {
    for light in &lights {
        // Each light keeps its own transform, which is relative to either the camera or the
        // world.
        if camera_light.0 {
            commands.entity(light).insert(ChildOf(*camera));
        } else {
            commands.entity(light).remove::<ChildOf>();
        }
    }
}

/// One of the studio's lights.
struct Light {
    /// The place from which the light shines towards the origin.
    from: Vec3,
    /// The brightness, in lux.
    lux: f32,
}

/// The studio for something that faces +Z. The main light is well to the side of the viewer,
/// because light from straight ahead flattens a groove as much as no light at all.
const STUDIO: [Light; 3] = [
    // The main light, from the upper left of the front.
    Light {
        from: Vec3::new(-0.8, 0.9, 0.8),
        lux: 2_600.0,
    },
    // A softer light from the right, for what the main light leaves dark.
    Light {
        from: Vec3::new(1.0, 0.1, 0.6),
        lux: 800.0,
    },
    // A dim light from behind, which highlights edges and lights the back.
    Light {
        from: Vec3::new(0.4, 0.5, -1.0),
        lux: 1_000.0,
    },
];

/// The studio's lights. Spawned on their own, they light the front of a model. As children of a
/// camera, which looks along its own -Z, they light whatever it looks at.
pub fn studio() -> impl Iterator<Item = impl Bundle> {
    STUDIO.iter().map(|light| {
        (
            DirectionalLight {
                illuminance: light.lux,
                // The preview is drawn in a box, so its shadow would be that of the box.
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::default().looking_to(-light.from, Vec3::Y),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The direction of the main light, with the camera behind the model.
    #[test]
    fn the_lights_follow_the_camera_while_asked_to() {
        let mut app = App::new();
        app.add_plugins((TransformPlugin, LightingPlugin));
        let behind = Transform::from_xyz(0.0, 0.0, -5.0).looking_at(Vec3::ZERO, Vec3::Y);
        app.world_mut().spawn((MainCamera, behind));
        let mut shines = |on| {
            app.insert_resource(CameraLight(on));
            app.update();
            let mut lights = (app.world_mut()).query::<(&DirectionalLight, &GlobalTransform)>();
            let lights = lights.iter(app.world());
            let main = lights.max_by(|(a, _), (b, _)| a.illuminance.total_cmp(&b.illuminance));
            *main.unwrap().1.forward()
        };
        let toward_back = shines(false).z;
        assert!(toward_back < 0.0, "onto the model's front");
        assert!((shines(true).z + toward_back).abs() < 1e-5, "onto its back");
        assert!((shines(false).z - toward_back).abs() < 1e-5, "as before");
    }
}

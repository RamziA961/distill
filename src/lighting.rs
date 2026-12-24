//! The lights the model is seen by: three, as in a photographer's studio, from directions
//! rather than points, so a model of any size is lit the same. The scene's stay where they
//! are, lighting the model's front the most, unless [`CameraLight`] has them follow the
//! camera.

use bevy::prelude::*;

use crate::camera::MainCamera;

/// Whether the scene's lights follow the 3D view's camera, so whatever it faces is well lit.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CameraLight(pub bool);

/// One of the scene's lights.
#[derive(Component)]
struct SceneLight;

/// Lights the scene, as [`CameraLight`] says.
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

/// Puts the scene's lights on the camera, or back where they shine on the model's front.
fn follow_camera(
    mut commands: Commands,
    camera_light: Res<CameraLight>,
    camera: Single<Entity, With<MainCamera>>,
    lights: Query<Entity, With<SceneLight>>,
) {
    for light in &lights {
        // Each keeps its own transform, now from the camera and now from the world.
        if camera_light.0 {
            commands.entity(light).insert(ChildOf(*camera));
        } else {
            commands.entity(light).remove::<ChildOf>();
        }
    }
}

/// A light of the studio.
struct Light {
    /// Where it shines from, towards the origin.
    from: Vec3,
    /// How bright, in lux.
    lux: f32,
}

/// The studio, for what faces +z: well to the side of the viewer, as light from straight
/// ahead flattens a groove as much as no light does.
const STUDIO: [Light; 3] = [
    // The main light, from the front's upper left.
    Light {
        from: Vec3::new(-0.8, 0.9, 0.8),
        lux: 2_600.0,
    },
    // A softer one from the right, for what the main one leaves dark.
    Light {
        from: Vec3::new(1.0, 0.1, 0.6),
        lux: 800.0,
    },
    // A dim one from behind, which picks out edges and lights the back.
    Light {
        from: Vec3::new(0.4, 0.5, -1.0),
        lux: 1_000.0,
    },
];

/// The studio's lights. Spawned as they are they light a model's front, and as children of a
/// camera, which looks along its own -z, whatever it faces.
pub fn studio() -> impl Iterator<Item = impl Bundle> {
    STUDIO.iter().map(|light| {
        (
            DirectionalLight {
                illuminance: light.lux,
                // The preview is drawn in a box, whose shadow would be the box's.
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

    /// How the main light shines, with the camera behind the model.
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

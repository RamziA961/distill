//! The lights the model is seen by: three, as in a photographer's studio, from directions
//! rather than points, so a model of any size is lit the same.

use bevy::prelude::*;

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

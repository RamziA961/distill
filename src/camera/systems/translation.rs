use bevy::prelude::*;

use crate::camera::{configuration::CameraConfiguration, marker::CameraMarker};

pub fn camera_translation_system<C>(
    mut camera_transforms: Query<&mut Transform, With<C>>,
    keyboard: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    camera_config: Res<CameraConfiguration<C>>,
) where
    C: CameraMarker + Component + Clone,
{
    let direction = movement_direction(&keyboard);
    if direction == Vec3::ZERO {
        return;
    }

    let distance = camera_config.translation_velocity * time.delta_secs();
    for mut transform in camera_transforms.iter_mut() {
        let step = transform.rotation * direction * distance;
        transform.translation += step;
    }
}

/// Unit direction in camera space for the held movement keys, or zero if none are held or
/// they cancel out. Diagonals are as fast as straight moves.
fn movement_direction(keyboard: &ButtonInput<KeyCode>) -> Vec3 {
    const KEYS: [(KeyCode, Vec3); 4] = [
        (KeyCode::KeyW, Vec3::NEG_Z),
        (KeyCode::KeyS, Vec3::Z),
        (KeyCode::KeyA, Vec3::NEG_X),
        (KeyCode::KeyD, Vec3::X),
    ];

    KEYS.iter()
        .filter(|(key, _)| keyboard.pressed(*key))
        .map(|(_, direction)| *direction)
        .sum::<Vec3>()
        .normalize_or_zero()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(keys: &[KeyCode]) -> ButtonInput<KeyCode> {
        let mut input = ButtonInput::default();
        for key in keys {
            input.press(*key);
        }
        input
    }

    #[test]
    fn single_key_moves_one_unit() {
        assert_eq!(movement_direction(&held(&[KeyCode::KeyW])), Vec3::NEG_Z);
    }

    #[test]
    fn diagonal_is_normalized() {
        let direction = movement_direction(&held(&[KeyCode::KeyW, KeyCode::KeyD]));
        assert!((direction.length() - 1.0).abs() < 1e-6);
        assert!(direction.abs_diff_eq(Vec3::new(1.0, 0.0, -1.0).normalize(), 1e-6));
    }

    #[test]
    fn opposite_keys_and_other_keys_do_not_move() {
        assert_eq!(
            movement_direction(&held(&[KeyCode::KeyW, KeyCode::KeyS])),
            Vec3::ZERO
        );
        assert_eq!(movement_direction(&held(&[KeyCode::KeyQ])), Vec3::ZERO);
    }
}

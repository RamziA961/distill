//! The same model in other places and sizes.

use glam::{EulerRot, Quat};

use super::*;

#[test]
fn it_does_not_matter_how_a_model_lies() {
    let turn = Quat::from_euler(EulerRot::XYZ, 0.4, 1.1, -0.3);
    let faces = all_faces(|p| block(turn * (p - Vec3::new(0.3, -0.2, 0.7))));
    assert_eq!(kinds(&faces), [6, 0, 1, 1, 0]);
}

#[test]
fn it_does_not_matter_how_large_a_model_is() {
    for size in [1e-4, 0.03, 30.0, 1000.0] {
        // A radius that is not round has to stay as it is.
        let sized = |p: Vec3| size * block_with_hole(6.137, p / size);
        let faces = faces_within(24.0 * size, sized);
        assert_eq!(kinds(&faces), [6, 0, 1, 1, 0], "at {size} times the size");
        assert!(faces.unrecognised().is_empty());
        let size = f64::from(size);
        for face in faces.list() {
            assert!(face.off < 1e-3 * size, "{face:?}");
            match face.surface {
                Surface::Cylinder(hole) => {
                    assert!((hole.radius / size - 6.137).abs() < 1e-4, "{hole:?}");
                }
                Surface::Cone(bevel) => assert!(bevel.radius > 0.0, "{bevel:?}"),
                _ => {}
            }
        }
    }
}

#[test]
fn a_model_can_be_far_from_the_origin() {
    // All of it is within 24 of this point.
    let middle = Vec3::new(900.0, -700.0, 400.0);
    let moved = |p: Vec3| block(p - middle);
    let bounds = Aabb::new(middle - 24.0, middle + 24.0);
    let (mesh, voxel) = mesh_in(bounds, moved);
    let Ok(faces) = block_on(recognise(&mesh, voxel, &mut Formula(moved)));
    assert_eq!(kinds(&faces), [6, 0, 1, 1, 0]);
}

/// A script can bend the field so that it no longer gives true distances. The surface is the same.
#[test]
fn the_field_can_change_more_slowly_than_a_distance() {
    let turn = Quat::from_euler(EulerRot::XYZ, 0.4, 1.1, -0.3);
    for steepness in [0.5, 0.3, 0.1] {
        let faces = all_faces(|p| steepness * block(turn * p));
        assert_eq!(kinds(&faces), [6, 0, 1, 1, 0], "{steepness} times as steep");
    }
}

/// Functions such as `atan2` are not exact on a GPU.
#[test]
fn distances_do_not_have_to_be_exact() {
    for noise in [1e-4, 1.5e-4, 2e-4, 3e-4, 1e-3] {
        let faces = all_faces(|p| {
            let wave = (7.0 * p.x).sin() * (6.0 * p.y + 1.0).sin() * (8.0 * p.z + 2.0).sin();
            block(p) + noise * wave
        });
        assert_eq!(kinds(&faces), [6, 0, 1, 1, 0], "with a noise of {noise}");
    }
}

//! Voxelization in the render world and the readback.

use bevy::prelude::*;
use distill_core::surface_nets;

use super::{has_gpu, headless_app, is_computed, read_back, spawn_sphere, update_until};
use distill_bevy::{SdfData, VoxelResolution};

/// Checks an entity's SDF against a sphere: every voxel within one voxel of the true
/// distance, negative inside, and the surface nets mesh within one voxel of the surface.
fn assert_sphere_sdf(world: &World, entity: Entity, center: Vec3, radius: f32) {
    let grid = world.get::<SdfData>(entity).unwrap().grid;
    let values = read_back(world, entity);
    assert_eq!(values.len(), grid.voxel_count());

    let tolerance = grid.voxel_size;
    let n = grid.resolution;
    let voxels =
        (0..n).flat_map(|z| (0..n).flat_map(move |y| (0..n).map(move |x| UVec3::new(x, y, z))));
    for voxel in voxels {
        let p = grid.voxel_center(voxel);
        let value = values[grid.linear_index(voxel)];
        let expected = p.distance(center) - radius;
        assert!(
            (value - expected).abs() < tolerance,
            "voxel at {p}: {value}, expected {expected}"
        );
    }

    let mesh = surface_nets(&grid, &values);
    assert!(!mesh.is_empty());
    for &p in &mesh.positions {
        assert!(
            (p.distance(center) - radius).abs() < tolerance,
            "vertex at {p}"
        );
    }
}

#[test]
fn a_mesh_is_voxelized_and_read_back() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    update_until(&mut app, "the SDF", |world| is_computed(world, sphere));
    assert_sphere_sdf(app.world(), sphere, Vec3::ZERO, 1.0);
}

/// Meshes waiting together are voxelized in the same frame, each into its own grid.
#[test]
fn several_meshes_are_voxelized_together() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let spheres = [
        (Vec3::ZERO, 1.0),
        (Vec3::new(3.0, -1.0, 2.0), 0.5),
        (Vec3::new(-20.0, 5.0, 0.0), 4.0),
    ]
    .map(|(center, radius)| (spawn_sphere(&mut app, center, radius), center, radius));

    update_until(&mut app, "the first SDF", |world| {
        spheres.iter().any(|&(e, ..)| is_computed(world, e))
    });
    for &(entity, center, radius) in &spheres {
        assert!(
            is_computed(app.world(), entity),
            "sphere at {center} was not voxelized with the others"
        );
        assert_sphere_sdf(app.world(), entity, center, radius);
    }
}

/// The grid takes the resolution set when the mesh is voxelized.
#[test]
fn a_mesh_is_voxelized_at_the_resolution_set() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    app.insert_resource(VoxelResolution(64));
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    update_until(&mut app, "the SDF", |world| is_computed(world, sphere));
    assert_eq!(
        app.world().get::<SdfData>(sphere).unwrap().grid.resolution,
        64
    );
    assert_sphere_sdf(app.world(), sphere, Vec3::ZERO, 1.0);
}

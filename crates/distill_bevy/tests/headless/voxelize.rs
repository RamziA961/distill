//! Tests voxelization in the render world, and reading the result back.

use bevy::{prelude::*, tasks::block_on};
use distill_core::surface_nets;

use super::{headless_app, is_computed, matches_distance, read_back, spawn_sphere, update_until};
use distill_bevy::{BRICK_BYTES, BrickBudget, Coarsened, SdfData, VoxelResolution};
use test_tag::tag;

/// Checks an entity's SDF against a sphere. Every voxel must be close to the true distance (see
/// [`matches_distance`]), and the surface nets mesh must be within one voxel of the surface.
fn assert_sphere_sdf(world: &World, entity: Entity, center: Vec3, radius: f32) {
    let grid = world.get::<SdfData>(entity).unwrap().grid;
    let values = read_back(world, entity);
    assert_eq!(values.len(), grid.voxel_count());

    let tolerance = grid.voxel_size;
    for voxel in grid.indices() {
        let p = grid.voxel_center(voxel);
        let value = values[grid.linear_index(voxel)];
        let expected = p.distance(center) - radius;
        assert!(
            matches_distance(&grid, value, expected),
            "voxel at {p}: {value}, expected {expected}"
        );
    }

    let mesh = block_on(surface_nets(
        &distill_core::Field::new(grid, &values).unwrap(),
    ));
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
    let mut app = headless_app();
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    update_until(&mut app, "the SDF", |world| is_computed(world, sphere));
    assert_sphere_sdf(app.world(), sphere, Vec3::ZERO, 1.0);
}

/// Meshes that are waiting at the same time are voxelized in the same frame, each into its own
/// grid.
#[test]
fn several_meshes_are_voxelized_together() {
    let mut app = headless_app();
    // Small enough that each mesh is voxelized in one frame. A larger grid is voxelized over
    // several frames, and how many depends on how long the GPU takes over each mesh.
    app.insert_resource(VoxelResolution(64));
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

/// The grid uses the resolution that is set when the mesh is voxelized.
#[test]
fn a_mesh_is_voxelized_at_the_resolution_set() {
    let mut app = headless_app();
    app.insert_resource(VoxelResolution(64));
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    update_until(&mut app, "the SDF", |world| is_computed(world, sphere));
    assert_eq!(
        app.world().get::<SdfData>(sphere).unwrap().grid.resolution,
        UVec3::splat(64)
    );
    assert_sphere_sdf(app.world(), sphere, Vec3::ZERO, 1.0);
}

/// If the bricks of a mesh exceed the budget, the mesh is voxelized again with coarser voxels,
/// as coarse as necessary, and this is reported.
#[tag(budget)]
#[test]
fn a_mesh_over_the_brick_budget_is_voxelized_coarser() {
    let mut app = headless_app();
    app.insert_resource(VoxelResolution(64));
    app.insert_resource(BrickBudget(100 * BRICK_BYTES));
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    update_until(&mut app, "the SDF", |world| is_computed(world, sphere));
    let coarsened = *app.world().get::<Coarsened>(sphere).unwrap();
    assert!(coarsened.resolution < 64, "{coarsened:?}");
    assert_eq!(coarsened.most, 100);
    assert!(coarsened.bricks > 100, "{coarsened:?}");
    assert_eq!(
        app.world().get::<SdfData>(sphere).unwrap().grid.resolution,
        UVec3::splat(coarsened.resolution)
    );
    assert_sphere_sdf(app.world(), sphere, Vec3::ZERO, 1.0);
}

//! Tests measuring how far each step reads its input, which the steps do not declare. A step
//! that reads deep inside or far outside its input's surface must read exact values there. The
//! mesh must only be voxelized once, as deep as the steps need.

use bevy::prelude::*;
use distill_bevy::{MeshBand, PipelineStatus, PipelineStep, SdfData, SdfPipeline, VoxelizedSdf};
use distill_core::SdfGrid;
use test_tag::tag;

use super::{add_pipeline, add_script, headless_app, read_back, spawn_mesh, update_until};

/// Runs frames until `entity`'s pipeline settles. Returns how many times its mesh is voxelized,
/// either on a new grid or with a deeper band.
fn settle_counting_voxelizes(app: &mut App, entity: Entity, what: &str) -> usize {
    let mut seen: Vec<(SdfGrid, MeshBand)> = Vec::new();
    update_until(app, what, |world| {
        if let Some(voxelized) = world.get::<VoxelizedSdf>(entity) {
            let now = (voxelized.grid, voxelized.band());
            if seen.last() != Some(&now) {
                seen.push(now);
            }
        }
        world
            .get::<PipelineStatus>(entity)
            .is_some_and(PipelineStatus::is_settled)
    });
    seen.len()
}

/// A cube that reaches 1 from its centre along each axis, tilted so that no face lies along the
/// grid.
fn tilted_cube(app: &mut App) -> (Entity, Quat) {
    let tilt = Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    let mesh = Cuboid::from_length(2.0).mesh().build().rotated_by(tilt);
    (spawn_mesh(app, mesh), tilt)
}

/// This shell does not say how deep it reads. Its inner wall is 0.3 inside a tilted cube, many
/// voxels past the band around the surface. The wall must be exactly where the true distance
/// puts it, including its creases, as if the field held exact values everywhere. The mesh must
/// only be voxelized once. If the wall were read from the corners of the cube's cells, its
/// creases would be wrong by a voxel or more.
#[tag(field)]
#[test]
fn a_shell_that_declares_nothing_reads_exact_values() {
    let mut app = headless_app();
    let shell = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - 0.3); }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(shell)]);
    let (cube, tilt) = tilted_cube(&mut app);
    app.world_mut()
        .entity_mut(cube)
        .insert(SdfPipeline::new(pipeline));
    let voxelizes = settle_counting_voxelizes(&mut app, cube, "the shell to settle");
    assert_eq!(voxelizes, 1);

    let world = app.world();
    let grid = world.get::<SdfData>(cube).unwrap().grid;
    let values = read_back(world, cube);
    let mut inner = 0;
    for v in grid.indices() {
        let p = grid.voxel_center(v);
        let local = tilt.inverse() * p;
        // Inside the cube, where the inner wall is, this is minus the distance to the nearest
        // face.
        let d = (local.abs() - 1.0).max_element();
        let expected = d.max(-d - 0.3);
        if d > -0.15 || expected.abs() > 2.0 * grid.voxel_size {
            continue;
        }
        inner += 1;
        let value = values[grid.linear_index(v)];
        assert!(
            (value - expected).abs() < 0.5 * grid.voxel_size,
            "at {p}: {value}, expected {expected}"
        );
    }
    assert!(inner > 100, "only {inner} voxels about the inner wall");
}

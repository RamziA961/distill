//! The room a grid leaves around its mesh: as far as the steps say they reach, and more on
//! any side their result comes close to.

use bevy::prelude::*;
use distill_bevy::{
    GridRoom, PipelineStatus, PipelineStep, ScriptSource, SdfData, SdfPipeline, Sides,
};

use super::{
    OFFSET, add_pipeline, add_script, edit_pipeline, has_gpu, headless_app, is_offset,
    piped_sphere, read_back, spawn_mesh, update_until,
};

fn room(world: &World, entity: Entity) -> &GridRoom {
    world.get::<GridRoom>(entity).unwrap()
}

fn settle(app: &mut App, entity: Entity, what: &str) {
    update_until(app, what, |world| {
        world
            .get::<PipelineStatus>(entity)
            .is_some_and(PipelineStatus::is_settled)
    });
}

/// Each face's lowest value in `values`, a field on `entity`'s grid, in the order -x, +x,
/// -y, +y, -z, +z.
fn face_minimums(world: &World, entity: Entity, values: &[f32]) -> [f32; 6] {
    let grid = world.get::<SdfData>(entity).unwrap().grid;
    let n = grid.resolution;
    std::array::from_fn(|face| {
        let (axis, high) = (face / 2, face % 2 == 1);
        grid.indices()
            .filter(|v| v[axis] == if high { n[axis] - 1 } else { 0 })
            .map(|v| values[grid.linear_index(v)])
            .fold(f32::INFINITY, f32::min)
    })
}

#[test]
fn a_step_that_says_how_far_it_reaches_gets_that_much_room() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let pipeline = add_pipeline(
        &mut app,
        vec![PipelineStep::new(script).with_values([("amount", 1.0)])],
    );
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    settle(&mut app, sphere, "the pipeline to settle");
    // A sphere 2 across grown by 1 on every side: room in steps of an eighth of it.
    let world = app.world();
    assert_eq!(room(world, sphere).applied(), Some(Sides::splat(1.0)));
    assert_eq!(room(world, sphere).grown(), Sides::ZERO);
    assert!(is_offset(world, sphere, 1.0));
    let grid = world.get::<SdfData>(sphere).unwrap().grid;
    assert!(grid.extent().min_element() > 4.0, "{:?}", grid.extent());
    let minimums = face_minimums(world, sphere, &read_back(world, sphere));
    assert!(minimums.iter().all(|&m| m > 0.0), "{minimums:?}");

    // Reaching less, the room shrinks to what it needs, voxels shrink with it, and the
    // result is still the offset sphere.
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].values = vec![("amount".into(), 0.0)];
    });
    update_until(&mut app, "the room to shrink", |world| {
        room(world, sphere).applied() == Some(Sides::ZERO)
    });
    settle(&mut app, sphere, "the pipeline to settle again");
    let world = app.world();
    assert!(is_offset(world, sphere, 0.0));
    assert!(world.get::<SdfData>(sphere).unwrap().grid.voxel_size < grid.voxel_size);
}

/// A rod lying along x, stood upright by a step that turns it and does not say how far it
/// reaches. The result reaches the grid's faces on ±y, which grow until it fits.
#[test]
fn a_rod_stood_upright_comes_out_whole() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let rod = spawn_mesh(&mut app, Cuboid::new(1.0, 0.2, 0.2).into());
    let script = add_script(
        &mut app,
        "import distill::script::sample_sdf;
         import distill::space::rotate;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return sample_sdf(rotate(p, vec3<f32>(0.0, 0.0, 1.0), 1.5707964));
         }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    app.world_mut()
        .entity_mut(rod)
        .insert(SdfPipeline::new(pipeline));
    settle(&mut app, rod, "the turned rod to settle");

    let world = app.world();
    let room = room(world, rod);
    assert_eq!(room.cut(), [false; 6]);
    let grown = room.grown();
    assert!(grown.low.y >= 0.4 && grown.high.y >= 0.4, "{grown:?}");
    assert_eq!((grown.low.x, grown.high.x), (0.0, 0.0), "{grown:?}");

    let values = read_back(world, rod);
    let minimums = face_minimums(world, rod, &values);
    assert!(minimums.iter().all(|&m| m > 0.0), "{minimums:?}");
    let grid = world.get::<SdfData>(rod).unwrap().grid;
    let volume = values.iter().filter(|&&v| v < 0.0).count() as f32 * grid.voxel_size.powi(3);
    assert!(
        (volume / 0.04 - 1.0).abs() < 0.03,
        "volume {volume}, not 0.04"
    );
}

/// A step that fills the grid, however large, grows it only so far, and says where it is
/// cut off.
#[test]
fn a_result_that_fills_the_grid_grows_it_only_so_far() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return min(d, -1.0); }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    settle(&mut app, sphere, "the pipeline to settle");
    let room = room(app.world(), sphere);
    assert_eq!(room.cut(), [true; 6]);
    // Twice the sphere's width on every side.
    assert_eq!(room.applied(), Some(Sides::splat(4.0)));
}

/// A script caught halfway through an edit that fills the grid grows every side; once the
/// edit is done, the room it no longer needs is taken back.
#[test]
fn room_a_passing_edit_grew_is_taken_back() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return min(d, -1.0); }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script.clone())]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    settle(&mut app, sphere, "the filled grid to settle");
    assert_eq!(room(app.world(), sphere).grown(), Sides::splat(4.0));

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }".into();
    // Back to within an eighth of the sphere's width.
    update_until(&mut app, "the grown room to be taken back", |world| {
        room(world, sphere).grown().high.max_element() <= 0.25
    });
    settle(&mut app, sphere, "the sphere to settle");
    assert!(is_offset(app.world(), sphere, 0.0));
}

/// A reach changed every frame, as a dragged value does, changes the room while the mesh
/// is being voxelized and its result checked. Once it settles, the result is still the
/// voxelized mesh, not a texture left unfilled, and the room is what the last reach asks.
#[test]
fn a_room_changed_every_frame_settles_on_the_mesh() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "override reach: f32 = 0.0;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    for frame in 0..40 {
        // Up and down by more than the band a room shrinks within.
        let reach = [0.0, 0.6, 1.2, 0.3][frame % 4];
        edit_pipeline(&mut app, &pipeline, |p| {
            p.steps[0].values = vec![("reach".into(), reach)];
        });
        super::update(&mut app);
    }
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].values = vec![("reach".into(), 0.0)];
    });
    settle(&mut app, sphere, "the pipeline to settle");
    let world = app.world();
    assert!(is_offset(world, sphere, 0.0), "the result is not its input");
    // The input itself is the sphere: a texture left unfilled would be its input too.
    let grid = world.get::<SdfData>(sphere).unwrap().grid;
    let values = read_back(world, sphere);
    for v in grid.indices() {
        let p = grid.voxel_center(v);
        let value = values[grid.linear_index(v)];
        assert!(
            (value - (p.length() - 1.0)).abs() < grid.voxel_size,
            "at {p}: {value}, not the sphere's {}",
            p.length() - 1.0
        );
    }
    assert_eq!(room(world, sphere).grown(), Sides::ZERO);
}

//! The room a grid leaves around its mesh: as far as the steps say they reach, and more on
//! any side their result comes close to.

use bevy::prelude::*;
use distill_bevy::{
    GridRoom, PipelineStatus, PipelineStep, ScriptSource, SdfData, SdfPipeline, Sides,
    VoxelResolution,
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
/// reaches. The result reaches the grid's faces on ±y, which grow until it fits, then
/// shrink to just hold it.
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
    // Room for the 0.4 it reaches past the mesh's bounds on ±y, and none on ±x.
    let applied = room.applied().unwrap();
    assert!(applied.low.y >= 0.4 && applied.high.y >= 0.4, "{applied:?}");
    assert_eq!((applied.low.x, applied.high.x), (0.0, 0.0), "{applied:?}");

    let values = read_back(world, rod);
    let minimums = face_minimums(world, rod, &values);
    assert!(minimums.iter().all(|&m| m > 0.0), "{minimums:?}");
    let grid = world.get::<SdfData>(rod).unwrap().grid;
    let volume = distill_core::Field::new(grid, &values).unwrap().volume();
    assert!(
        (volume / 0.04 - 1.0).abs() < 0.03,
        "volume {volume}, not 0.04"
    );
}

/// A step that fills the grid, however large, grows it once, finds the extra room makes no
/// difference, takes it back and says the result is cut off on every side.
#[test]
fn a_result_that_fills_the_grid_does_not_grow_it() {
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
    assert_eq!(room.applied(), Some(Sides::ZERO));
}

/// A ground plane under the model runs out of every side but the top, however large the
/// grid: those sides are cut, the top is not, and the grid stays fitted to the mesh. Moved
/// towards one of those sides instead, the model gets room there after all.
#[test]
fn a_ground_plane_leaves_the_grid_as_it_was() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return min(d, p.y + 0.5); }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script.clone())]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    settle(&mut app, sphere, "the pipeline to settle");
    let plane = room(app.world(), sphere);
    assert_eq!(plane.cut(), [true, true, true, false, true, true]);
    assert_eq!(plane.applied(), Some(Sides::ZERO));

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = "import distill::script::sample_sdf;
                 fn sdf(p: vec3<f32>, d: f32) -> f32 {
                     return sample_sdf(p - vec3<f32>(1.0, 0.0, 0.0));
                 }"
    .into();
    update_until(&mut app, "room for the moved sphere", |world| {
        room(world, sphere)
            .applied()
            .is_some_and(|room| room.high.x >= 1.0)
    });
    settle(&mut app, sphere, "the moved sphere to settle");
    assert_eq!(room(app.world(), sphere).cut(), [false; 6]);
}

/// A script caught halfway through an edit that moves the model grows the side it moves
/// towards; once the edit is done, the room it no longer needs is taken back.
#[test]
fn room_a_passing_edit_grew_is_taken_back() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "import distill::script::sample_sdf;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return sample_sdf(p - vec3<f32>(1.0, 0.0, 0.0));
         }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script.clone())]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    settle(&mut app, sphere, "the moved sphere to settle");
    let grown = room(app.world(), sphere).grown();
    assert!(grown.high.x >= 1.0, "{grown:?}");
    assert_eq!(room(app.world(), sphere).cut(), [false; 6]);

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

/// A turned cow, then shrunk: the shrink thins a part at the cow's far side to nothing,
/// leaving values just over zero where it was. Grown room cut back to the solid alone put
/// those values at a face, which counted as near and grew it again, round after round.
#[test]
fn a_part_shrunk_to_nothing_after_a_turn_settles() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    // The resolution the loop was found at: the rounding of room to whole steps and of the
    // grid to whole voxels decides which side comes near.
    app.insert_resource(VoxelResolution(256));
    let obj = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/models/cow.obj"
    ))
    .unwrap();
    let mesh = bevy_obj::mesh::load_obj_as_mesh(&obj, &bevy_obj::ObjSettings::default()).unwrap();
    let cow = spawn_mesh(&mut app, mesh);
    let turn = add_script(
        &mut app,
        "import distill::script::sample_sdf;
         import distill::space::rotate;
         // The centre of the cow's bounds.
         const centre = vec3<f32>(0.7761264, -0.438658, 0.0);
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let z = vec3<f32>(0.0, 0.0, 1.0);
             let y = vec3<f32>(0.0, 1.0, 0.0);
             return sample_sdf(rotate(rotate(p - centre, z, 0.7853982), y, 0.7853982) + centre);
         }",
    );
    let shrink = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d + 0.1; }",
    );
    let mut shrink_step = PipelineStep::new(shrink);
    shrink_step.enabled = false;
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(turn), shrink_step]);
    app.world_mut()
        .entity_mut(cow)
        .insert(SdfPipeline::new(pipeline.clone()));
    settle(&mut app, cow, "the turned cow to settle");

    edit_pipeline(&mut app, &pipeline, |p| p.steps[1].enabled = true);
    settle(&mut app, cow, "the shrunk cow to settle");
    let settled = room(app.world(), cow).applied();
    for _ in 0..60 {
        super::update(&mut app);
    }
    assert_eq!(room(app.world(), cow).applied(), settled);
    assert_eq!(room(app.world(), cow).cut(), [false; 6]);
}

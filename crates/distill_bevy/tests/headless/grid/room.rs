//! Tests the room that a grid leaves around its mesh. A rough look finds how far the result of
//! the steps reaches, which sets the room, and any side that a run's result comes close to gets
//! more.

use bevy::prelude::*;
use distill_bevy::{
    BrickBudget, GridRoom, PipelineStep, ScriptSource, SdfData, SdfPipeline, Sides, VoxelizedSdf,
};

use crate::{
    OFFSET, add_pipeline, add_script, headless_app, is_offset, piped_sphere, read_back, set_values,
    settle, settle_counting_grids, spawn_mesh, spawn_sphere, step_with, update_until,
};
use test_tag::tag;

fn room(world: &World, entity: Entity) -> &GridRoom {
    world.get::<GridRoom>(entity).unwrap()
}

/// The lowest value on each face in `values`, a field on `entity`'s grid, in the order -x, +x,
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
fn a_step_that_grows_the_model_gets_that_much_room() {
    let mut app = headless_app();
    let step = step_with(&mut app, OFFSET, &[("amount", 1.0)]);
    let pipeline = add_pipeline(&mut app, vec![step]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    settle(&mut app, sphere, "the pipeline to settle");
    // A sphere 2 wide, grown by 1 on every side. Room comes in steps of an eighth of a unit
    // here.
    let world = app.world();
    assert_eq!(room(world, sphere).applied(), Some(Sides::splat(1.0)));
    assert!(is_offset(world, sphere, 1.0));
    let grid = world.get::<SdfData>(sphere).unwrap().grid;
    assert!(grid.extent().min_element() > 4.0, "{:?}", grid.extent());
    let minimums = face_minimums(world, sphere, &read_back(world, sphere));
    assert!(minimums.iter().all(|&m| m > 0.0), "{minimums:?}");

    // The result now reaches less far. The room shrinks to what is needed, the voxels stay in
    // the same places, and the result is still the offset sphere.
    set_values(&mut app, &pipeline, 0, &[("amount", 0.0)]);
    update_until(&mut app, "the room to shrink", |world| {
        room(world, sphere).applied() == Some(Sides::ZERO)
    });
    settle(&mut app, sphere, "the pipeline to settle again");
    let world = app.world();
    assert!(is_offset(world, sphere, 0.0));
    let shrunk = world.get::<SdfData>(sphere).unwrap().grid;
    assert!(shrunk.resolution.cmplt(grid.resolution).all());
    assert!(shrunk.cells_from(&grid).is_some(), "{shrunk:?} of {grid:?}");
}

/// If a mesh is voxelized again because it needs more or less room, or because its first step
/// reads further, only the bricks that it does not have yet are sampled.
#[tag(voxelize, slow)]
#[test]
fn a_mesh_voxelized_again_keeps_its_bricks() {
    let mut app = headless_app();
    let step = step_with(&mut app, OFFSET, &[("amount", 0.0)]);
    let pipeline = add_pipeline(&mut app, vec![step]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    settle(&mut app, sphere, "the pipeline to settle");
    let voxelized = |app: &App| {
        let voxelized = app.world().get::<VoxelizedSdf>(sphere).unwrap();
        (voxelized.grid, voxelized.band(), voxelized.bricks())
    };
    let (mut grid, mut band, first) = voxelized(&app);
    assert_eq!(first.held, 0);
    let mut held = first.count();
    let (mut regrown, mut deepened) = (0, 0);
    for amount in [0.3, 0.6, 0.0] {
        set_values(&mut app, &pipeline, 0, &[("amount", amount)]);
        let grids = settle_counting_grids(&mut app, sphere, "the pipeline to settle again");
        assert!(is_offset(app.world(), sphere, amount as f32));
        let (now, now_band, bricks) = voxelized(&app);
        regrown += u32::from(now != grid);
        deepened += u32::from(now_band != band);
        if grids.len() == 1 {
            // The first field holds most of the bricks of the smaller of the two fields. The
            // exceptions are bricks that were chosen on one grid but not on the other, here
            // about one in nine.
            assert!(
                bricks.held * 20 >= held.min(bricks.count()) * 17,
                "at {amount}: {bricks:?}, of {held} held"
            );
        }
        (grid, band, held) = (now, now_band, bricks.count());
    }
    assert!(regrown > 0 && deepened > 0, "{regrown} {deepened}");
}

/// A rod that lies along x is stood upright by a step that turns it. The result reaches the
/// grid's faces on ±y. These sides grow until it fits, and then shrink to just contain it.
#[test]
fn a_rod_stood_upright_comes_out_whole() {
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
    // There must be room on ±y, where the result reaches 0.4 past the mesh's bounds, so that the
    // grid contains it with about two voxels to spare. There must be none on ±x.
    let applied = room.applied().unwrap();
    let grid = world.get::<SdfData>(rod).unwrap().grid;
    let spare = 1.5 * grid.voxel_size;
    let bounds = grid.bounds();
    assert!(
        bounds.min.y < -0.5 - spare && bounds.max.y > 0.5 + spare,
        "{applied:?} gives {bounds:?}"
    );
    assert!(applied.low.y > 0.0 && applied.high.y > 0.0, "{applied:?}");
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

/// This step fills the grid, however large it is. The grid grows once. The extra room turns out
/// to make no difference, so it is taken back, and the result is reported as cut off on every
/// side.
#[test]
fn a_result_that_fills_the_grid_does_not_grow_it() {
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

/// A ground plane under the model reaches out of every side except the top, however large the
/// grid is. Those sides are cut, the top is not, and the grid stays fitted to the mesh. If the
/// model is then moved towards one of those sides, it does get room there.
#[test]
fn a_ground_plane_leaves_the_grid_as_it_was() {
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

/// A script is caught halfway through an edit, in a state that moves the model. The side that
/// the model moves towards grows. Once the edit is finished, that room is no longer needed and
/// is taken back.
#[test]
fn room_a_passing_edit_grew_is_taken_back() {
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
    // This is the room for the distance of 1 that it moved, to within the voxel that the grid's
    // margin holds.
    let reached = room(app.world(), sphere).reached();
    let voxel = app.world().get::<SdfData>(sphere).unwrap().grid.voxel_size;
    assert!(reached.high.x >= 1.0 - voxel, "{reached:?}");
    assert_eq!(room(app.world(), sphere).cut(), [false; 6]);

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }".into();
    // This is back to within an eighth of the sphere's width.
    update_until(&mut app, "the grown room to be taken back", |world| {
        room(world, sphere).reached().high.max_element() <= 0.25
    });
    settle(&mut app, sphere, "the sphere to settle");
    assert!(is_offset(app.world(), sphere, 0.0));
}

/// An offset changes in every frame, like a value that is being dragged. The room then changes
/// while the mesh is still being voxelized and its result is being checked. Once everything
/// settles, the result must still match the voxelized mesh, and not a texture that was never
/// filled. The room must be what the last offset needs.
#[test]
fn a_room_changed_every_frame_settles_on_the_mesh() {
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "override amount: f32 = 0.0;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    for frame in 0..40 {
        // Change it up and down by more than the slack within which room does not shrink.
        let amount = [0.0, 0.6, 1.2, 0.3][frame % 4];
        set_values(&mut app, &pipeline, 0, &[("amount", amount)]);
        crate::update(&mut app);
    }
    set_values(&mut app, &pipeline, 0, &[("amount", 0.0)]);
    settle(&mut app, sphere, "the pipeline to settle");
    let world = app.world();
    assert!(is_offset(world, sphere, 0.0), "the result is not its input");
    // Check that the input itself is the sphere too. If a texture had not been filled, it would
    // be the step's input as well.
    let grid = world.get::<SdfData>(sphere).unwrap().grid;
    let values = read_back(world, sphere);
    for v in grid.indices() {
        let p = grid.voxel_center(v);
        let value = values[grid.linear_index(v)];
        assert!(
            crate::matches_distance(&grid, value, p.length() - 1.0),
            "at {p}: {value}, not the sphere's {}",
            p.length() - 1.0
        );
    }
    assert_eq!(room(world, sphere).reached(), Sides::ZERO);
}

/// A body with a thin plate on top is moved up past the grid and then shrunk. Shrinking makes
/// the plate vanish, but leaves values just above zero where it was, outside the solid. When the
/// room was cut back to the solid alone, those values lay on a face, which counted as close and
/// made the room grow again, over and over.
#[test]
fn a_part_shrunk_to_nothing_after_a_move_settles() {
    let mut app = headless_app();
    // A unit cube, with a plate 0.18 thick that is 1.5 above it.
    let mut mesh = Mesh::from(Cuboid::new(1.0, 1.0, 1.0));
    let plate = Mesh::from(Cuboid::new(0.6, 1.5, 0.18)).translated_by(Vec3::new(0.0, 1.25, 0.0));
    mesh.merge(&plate).unwrap();
    let model = spawn_mesh(&mut app, mesh);
    // This moves the model up without saying how far, and the grid must grow to fit it.
    let up = add_script(
        &mut app,
        "import distill::script::sample_sdf;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return sample_sdf(p - vec3<f32>(0.0, 1.5, 0.0));
         }",
    );
    // This shrinks the model by more than half the plate's thickness, 0.09, so that the plate
    // vanishes. It is little enough to leave values there that are within two voxels of a
    // surface.
    let shrink = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d + 0.1; }",
    );
    let pipeline = add_pipeline(
        &mut app,
        vec![PipelineStep::new(up), PipelineStep::new(shrink)],
    );
    app.world_mut()
        .entity_mut(model)
        .insert(SdfPipeline::new(pipeline));
    settle(&mut app, model, "the moved and shrunk model to settle");
    let settled = room(app.world(), model).applied();
    for _ in 0..60 {
        crate::update(&mut app);
    }
    assert_eq!(room(app.world(), model).applied(), settled);
    assert_eq!(room(app.world(), model).cut(), [false; 6]);
}

/// This model is squashed flat, and its field is scaled down to match. The step reads past the
/// grid's edge above the model and only keeps a quarter of every distance, so the values at the
/// faces are small and depend on the grid's room. When the room followed those values, it grew
/// for a solid that was nowhere near the faces, and then grew and shrank forever. The solid does
/// not need any room.
#[test]
fn a_result_whose_values_depend_on_the_room_settles() {
    let mut app = headless_app();
    let flatten = add_script(
        &mut app,
        "import distill::script::sample_sdf;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let q = vec3<f32>(p.x, -1.0 + (p.y + 1.0) / 0.25, p.z);
             return sample_sdf(q) * 0.25;
         }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(flatten)]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    settle(&mut app, sphere, "the flattened sphere to settle");
    let settled = room(app.world(), sphere).applied();
    assert_eq!(room(app.world(), sphere).reached(), Sides::ZERO);
    for _ in 0..60 {
        crate::update(&mut app);
    }
    assert_eq!(room(app.world(), sphere).applied(), settled);
    assert!(room(app.world(), sphere).is_settled());
    // The values at the faces are small, but they rise or stay the same past them, so no part is
    // lost.
    assert_eq!(room(app.world(), sphere).heads_past(), [false; 6]);
}

/// A step puts a part completely outside the grid, just past a face. No voxel is inside it, so
/// there is nothing for the room to follow. The face is reported, and the room stays as it was.
#[test]
fn a_part_just_past_the_grid_is_reported() {
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script.clone())]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    settle(&mut app, sphere, "the sphere to settle");
    assert_eq!(room(app.world(), sphere).heads_past(), [false; 6]);
    let grid = app.world().get::<SdfData>(sphere).unwrap().grid;
    let applied = room(app.world(), sphere).applied();

    // Everything beyond a plane 0.4 voxels past the +x face is solid.
    let at = grid.min.x + grid.extent().x + 0.4 * grid.voxel_size;
    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = format!("fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return min(d, {at:?} - p.x); }}");
    update_until(&mut app, "the part past +x to be reported", |world| {
        room(world, sphere).heads_past()[1]
    });
    settle(&mut app, sphere, "the sphere to settle");
    assert_eq!(
        room(app.world(), sphere).heads_past(),
        [false, true, false, false, false, false]
    );
    assert_eq!(room(app.world(), sphere).applied(), applied);
}

/// A step adds a stud on a plate, half a unit higher than the plate's mesh. A rough look at the
/// result finds the stud before the grid is fitted, so the mesh is only voxelized once, on a
/// grid that contains it.
#[test]
fn a_step_growing_the_model_voxelizes_it_once() {
    let mut app = headless_app();
    let plate = spawn_mesh(&mut app, Cuboid::new(4.0, 1.0, 4.0).into());
    // A cylinder with a radius of 0.4, from y = 0.4 to 1.0. The top of the plate is at 0.5.
    let stud = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let w = vec2<f32>(length(p.xz) - 0.4, abs(p.y - 0.7) - 0.3);
             return min(d, min(max(w.x, w.y), 0.0) + length(max(w, vec2<f32>(0.0))));
         }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(stud)]);
    app.world_mut()
        .entity_mut(plate)
        .insert(SdfPipeline::new(pipeline));
    let grids = settle_counting_grids(&mut app, plate, "the plate and stud to settle");
    assert_eq!(grids.len(), 1, "voxelized on {grids:?}");
    let world = app.world();
    let room = room(world, plate);
    assert_eq!(room.cut(), [false; 6]);
    let grid = world.get::<SdfData>(plate).unwrap().grid;
    assert!(
        grid.bounds().max.y > 1.0 + grid.voxel_size,
        "{:?}",
        grid.bounds()
    );
    // There is only room at the top, where the stud is.
    let applied = room.applied().unwrap();
    assert!(applied.high.y >= 0.5, "{applied:?}");
    assert_eq!(
        applied.high.x + applied.low.x + applied.low.y,
        0.0,
        "{applied:?}"
    );
    let minimums = face_minimums(world, plate, &read_back(world, plate));
    assert!(minimums.iter().all(|&m| m > 0.0), "{minimums:?}");
}

/// Before the mesh is voxelized, the look finds that a ground plane reaches out of even the
/// largest grid. The mesh is then voxelized once, on a grid fitted to it, and those sides are
/// cut.
#[test]
fn a_ground_plane_is_cut_without_growing_the_grid() {
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return min(d, p.y + 0.5); }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    app.world_mut()
        .entity_mut(sphere)
        .insert(SdfPipeline::new(pipeline));
    let grids = settle_counting_grids(&mut app, sphere, "the pipeline to settle");
    assert_eq!(grids.len(), 1, "voxelized on {grids:?}");
    let room = room(app.world(), sphere);
    assert_eq!(room.cut(), [true, true, true, false, true, true]);
    assert_eq!(room.applied(), Some(Sides::ZERO));
}

/// After an edit that moves the model past the grid, the steps run on the old grid while a rough
/// look is on its way. The check of that run's faces is for a grid that the look replaces, so it
/// must not make anything grow. The mesh is only voxelized once more, on the grid that the look
/// asks for.
#[test]
fn an_edit_moving_the_model_voxelizes_it_once_more() {
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script.clone())]);
    let sphere = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = "import distill::script::sample_sdf;
                 fn sdf(p: vec3<f32>, d: f32) -> f32 {
                     return sample_sdf(p - vec3<f32>(1.0, 0.0, 0.0));
                 }"
    .into();
    let grids = settle_counting_grids(&mut app, sphere, "the moved sphere to settle");
    assert_eq!(grids.len(), 2, "voxelized on {grids:?}");
    assert_eq!(room(app.world(), sphere).cut(), [false; 6]);
    assert!(room(app.world(), sphere).applied().unwrap().high.x >= 1.0);
}

/// A step adds a spike that is thinner than the cells of a rough look and stands between their
/// corners. A closer look finds it, so the mesh is only voxelized once, on a grid that contains
/// it.
#[test]
fn a_part_thinner_than_a_rough_looks_cells_voxelizes_the_mesh_once() {
    let mut app = headless_app();
    // The spike is 0.03 wide and reaches up to about y = 1.6. The cells are about 0.06 wide.
    let spike = add_script(
        &mut app,
        "import distill::sdf::capsule;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let a = vec3<f32>(0.035, 0.9, 0.035);
             return min(d, capsule(p, a, vec3<f32>(0.035, 1.58, 0.035), 0.015));
         }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(spike)]);
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    app.world_mut()
        .entity_mut(sphere)
        .insert(SdfPipeline::new(pipeline));
    let grids = settle_counting_grids(&mut app, sphere, "the sphere and spike to settle");
    assert_eq!(grids.len(), 1, "voxelized on {grids:?}");
    let room = room(app.world(), sphere);
    assert_eq!(room.cut(), [false; 6]);
    let applied = room.applied().unwrap();
    assert!((0.55..0.9).contains(&applied.high.y), "{applied:?}");
    assert_eq!(applied.high.x + applied.low.y, 0.0, "{applied:?}");
}

/// A run without enough room for its bricks is repeated. What is missing from it must not take
/// any room away: the grid stays as the rough look set it.
#[tag(budget)]
#[test]
fn a_run_short_of_bricks_does_not_change_the_room() {
    let mut app = headless_app();
    // A ball well outside the sphere, full of thin slabs. It needs many times the bricks that
    // the steps get at first, based on the sphere.
    let slabs = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return max(length(p) - 2.2, abs(fract(p.x * 8.0) - 0.5) / 8.0 - 0.02);
         }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(slabs)]);
    let sphere = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    app.world_mut()
        .entity_mut(sphere)
        .insert(SdfPipeline::new(pipeline));
    let grids = settle_counting_grids(&mut app, sphere, "the slabs to settle");
    let sizes: Vec<_> = grids.iter().map(|grid| grid.resolution).collect();
    assert_eq!(sizes.len(), 1, "{sizes:?}");
}

/// If the budget changes, the bricks are counted again, but there is no new look at the result.
/// A side that the runs found to be cut, and that no look saw, stays cut.
#[tag(budget)]
#[test]
fn a_side_found_cut_stays_cut_under_another_budget() {
    let mut app = headless_app();
    // This rod has no end, and is too thin for the looks.
    let rod = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let rod = length(p.xz - vec2<f32>(0.053, 0.047)) - 0.012;
             return min(d, max(rod, -p.y));
         }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(rod)]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    let cut = |app: &App| room(app.world(), piped).cut();
    assert_eq!(cut(&app), [false, false, false, true, false, false]);
    app.insert_resource(BrickBudget(300 << 20));
    settle(&mut app, piped, "the bricks to be counted again");
    assert_eq!(cut(&app), [false, false, false, true, false, false]);
}

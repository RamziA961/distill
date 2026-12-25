//! The room a grid leaves around its mesh: as far as a rough look finds the steps' result
//! reaches, and more on any side a run's result comes close to.

use bevy::prelude::*;
use distill_bevy::{
    BRICK_BYTES, BrickBudget, Coarsened, GridRoom, MeshBand, Pipeline, PipelineStatus,
    PipelineStep, ScriptSource, SdfData, SdfPipeline, Sides, VoxelizeTargetMarker, VoxelizedSdf,
};
use distill_core::SdfGrid;

use super::{
    OFFSET, add_pipeline, add_script, edit_pipeline, headless_app, is_offset, piped_sphere,
    read_back, spawn_mesh, spawn_sphere, update_until,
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

/// Settles `entity`'s pipeline as [`settle`] does, giving each grid its mesh was voxelized
/// on, in turn.
fn settle_counting_grids(app: &mut App, entity: Entity, what: &str) -> Vec<SdfGrid> {
    let mut grids: Vec<SdfGrid> = Vec::new();
    update_until(app, what, |world| {
        if let Some(voxelized) = world.get::<VoxelizedSdf>(entity)
            && grids.last() != Some(&voxelized.grid)
        {
            grids.push(voxelized.grid);
        }
        world
            .get::<PipelineStatus>(entity)
            .is_some_and(PipelineStatus::is_settled)
    });
    grids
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
fn a_step_that_grows_the_model_gets_that_much_room() {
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
    assert!(is_offset(world, sphere, 1.0));
    let grid = world.get::<SdfData>(sphere).unwrap().grid;
    assert!(grid.extent().min_element() > 4.0, "{:?}", grid.extent());
    let minimums = face_minimums(world, sphere, &read_back(world, sphere));
    assert!(minimums.iter().all(|&m| m > 0.0), "{minimums:?}");

    // Reaching less, the room shrinks to what it needs, the voxels stay as they were, and
    // the result is still the offset sphere.
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].script_mut().unwrap().values = vec![("amount".into(), 0.0)];
    });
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

/// A mesh voxelized again for more room or less, or for a first step that reads further,
/// samples only bricks it did not hold.
#[test]
fn a_mesh_voxelized_again_keeps_its_bricks() {
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let pipeline = add_pipeline(
        &mut app,
        vec![PipelineStep::new(script).with_values([("amount", 0.0)])],
    );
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
        edit_pipeline(&mut app, &pipeline, |p| {
            p.steps[0].script_mut().unwrap().values = vec![("amount".into(), amount)];
        });
        let grids = settle_counting_grids(&mut app, sphere, "the pipeline to settle again");
        assert!(is_offset(app.world(), sphere, amount as f32));
        let (now, now_band, bricks) = voxelized(&app);
        regrown += u32::from(now != grid);
        deepened += u32::from(now_band != band);
        if grids.len() == 1 {
            // Its first field holds most bricks of the smaller of the two: all but some chosen
            // on one grid and not the other, about one in nine here.
            assert!(
                bricks.held * 20 >= held.min(bricks.count()) * 17,
                "at {amount}: {bricks:?}, of {held} held"
            );
        }
        (grid, band, held) = (now, now_band, bricks.count());
    }
    assert!(regrown > 0 && deepened > 0, "{regrown} {deepened}");
}

/// A rod lying along x, stood upright by a step that turns it. The result reaches the
/// grid's faces on ±y, which grow until it fits, then shrink to just hold it.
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
    // Room on ±y, where it reaches 0.4 past the mesh's bounds, so the grid holds it with
    // about two voxels to spare, and none on ±x.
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

/// A step that fills the grid, however large, grows it once, finds the extra room makes no
/// difference, takes it back and says the result is cut off on every side.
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

/// A ground plane under the model runs out of every side but the top, however large the
/// grid: those sides are cut, the top is not, and the grid stays fitted to the mesh. Moved
/// towards one of those sides instead, the model gets room there after all.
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

/// A script caught halfway through an edit that moves the model grows the side it moves
/// towards; once the edit is done, the room it no longer needs is taken back.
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
    // Room for the 1 it moved, to within the voxel the grid's margin holds.
    let reached = room(app.world(), sphere).reached();
    let voxel = app.world().get::<SdfData>(sphere).unwrap().grid.voxel_size;
    assert!(reached.high.x >= 1.0 - voxel, "{reached:?}");
    assert_eq!(room(app.world(), sphere).cut(), [false; 6]);

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }".into();
    // Back to within an eighth of the sphere's width.
    update_until(&mut app, "the grown room to be taken back", |world| {
        room(world, sphere).reached().high.max_element() <= 0.25
    });
    settle(&mut app, sphere, "the sphere to settle");
    assert!(is_offset(app.world(), sphere, 0.0));
}

/// An offset changed every frame, as a dragged value does, changes the room while the mesh
/// is being voxelized and its result checked. Once it settles, the result is still the
/// voxelized mesh, not a texture left unfilled, and the room is what the last offset asks.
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
        // Up and down by more than the band a room shrinks within.
        let amount = [0.0, 0.6, 1.2, 0.3][frame % 4];
        edit_pipeline(&mut app, &pipeline, |p| {
            p.steps[0].script_mut().unwrap().values = vec![("amount".into(), amount)];
        });
        super::update(&mut app);
    }
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].script_mut().unwrap().values = vec![("amount".into(), 0.0)];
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
            super::matches_distance(&grid, value, p.length() - 1.0),
            "at {p}: {value}, not the sphere's {}",
            p.length() - 1.0
        );
    }
    assert_eq!(room(world, sphere).reached(), Sides::ZERO);
}

/// A body with a thin plate on top, moved up past the grid and then shrunk: the shrink
/// thins the plate to nothing, leaving values just over zero where it was, past the solid.
/// Grown room cut back to the solid alone put those values at a face, which counted as
/// near and grew it again, round after round.
#[test]
fn a_part_shrunk_to_nothing_after_a_move_settles() {
    let mut app = headless_app();
    // A unit cube with a plate 0.18 thick standing 1.5 above it.
    let mut mesh = Mesh::from(Cuboid::new(1.0, 1.0, 1.0));
    let plate = Mesh::from(Cuboid::new(0.6, 1.5, 0.18)).translated_by(Vec3::new(0.0, 1.25, 0.0));
    mesh.merge(&plate).unwrap();
    let model = spawn_mesh(&mut app, mesh);
    // Moved up without saying how far, so the grid grows to fit it.
    let up = add_script(
        &mut app,
        "import distill::script::sample_sdf;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return sample_sdf(p - vec3<f32>(0.0, 1.5, 0.0));
         }",
    );
    // Shrunk by more than the plate's half thickness, 0.09, so the plate goes, but by
    // little enough that it leaves values within two voxels of the surface.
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
        super::update(&mut app);
    }
    assert_eq!(room(app.world(), model).applied(), settled);
    assert_eq!(room(app.world(), model).cut(), [false; 6]);
}

/// A model squashed flat with its field scaled down to match, which reads past the grid's
/// edge above it and keeps only a quarter of every distance, so its values at the faces
/// are small and depend on the grid's room. Room judged from those values grew for a
/// solid nowhere near the faces, and grew and shrank in turn for ever; the solid needs
/// none.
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
        super::update(&mut app);
    }
    assert_eq!(room(app.world(), sphere).applied(), settled);
    assert!(room(app.world(), sphere).is_settled());
    // Its values are small at the faces, but rise or hold past them: no part is lost.
    assert_eq!(room(app.world(), sphere).heads_past(), [false; 6]);
}

/// A part a step puts wholly outside the grid, just past a face, leaves no voxel inside it
/// for room to follow. The face is reported, and the room stays as it was.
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

    // Solid beyond a plane 0.4 voxels past the +x face.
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

/// A stud standing on a plate, half a unit above the plate's mesh, added by a step. A rough
/// look at the result finds the stud before the grid is fitted, so the mesh is voxelized
/// once, on a grid that holds it.
#[test]
fn a_step_growing_the_model_voxelizes_it_once() {
    let mut app = headless_app();
    let plate = spawn_mesh(&mut app, Cuboid::new(4.0, 1.0, 4.0).into());
    // A cylinder of radius 0.4 from y = 0.4 to 1.0, on the plate's top at 0.5.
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
    // Room only above, where the stud is.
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

/// A ground plane is found to run out of the largest grid before the mesh is voxelized:
/// the mesh is voxelized once, on a grid fitted to it, and those sides are cut.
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

/// An edit that moves the model past the grid is run on the old grid while a rough look
/// at it is on its way. That run's check of the faces is of a grid the look replaces, so
/// it grows nothing: the mesh is voxelized once more, on the grid the look asks for.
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

/// A spike a step adds, thinner than the cells of a rough look and standing between their
/// corners, is found by a closer look: the mesh is voxelized once, on a grid that holds it.
#[test]
fn a_part_thinner_than_a_rough_looks_cells_voxelizes_the_mesh_once() {
    let mut app = headless_app();
    // 0.03 wide, up to about y = 1.6, with cells about 0.06 a side.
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

/// A run without room for every brick it asks for is run again, and what it left out is no
/// reason to take room away: the grid stays as the rough look had it.
#[test]
fn a_run_short_of_bricks_does_not_change_the_room() {
    let mut app = headless_app();
    // A ball well past the sphere, full of thin slabs, for many times the bricks the
    // sphere has the steps given at first.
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

/// Slabs through every cell of a box larger than the sphere, so that both the room and the
/// resolution its mesh needs change with it.
const SLABS: &str = "
    fn sdf(p: vec3<f32>, d: f32) -> f32 {
        let q = abs(p) - vec3<f32>(1.5);
        let inside = length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
        return max(abs(fract(p.x * 8.0) - 0.5) / 8.0 - 0.01, inside);
    }
";

/// A step that needs a coarser mesh has it voxelized once when switched on, there, and gives
/// the same result however often it is switched off and on.
#[test]
fn a_heavy_step_switched_off_and_on_voxelizes_the_mesh_once_a_time() {
    let mut app = headless_app();
    app.insert_resource(BrickBudget(2500 * BRICK_BYTES));
    let script = add_script(&mut app, SLABS);
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    let switch = |app: &mut App, on: bool| {
        edit_pipeline(app, &pipeline, |p| p.steps[0].enabled = on);
        settle_counting_grids(app, piped, "the step to be switched")
    };
    let coarsened = |app: &App| app.world().get::<Coarsened>(piped).copied();

    let known = coarsened(&app).expect("the slabs take more than the budget");
    let grid = app.world().get::<SdfData>(piped).unwrap().grid;
    let result = read_back(app.world(), piped);
    for _ in 0..2 {
        switch(&mut app, false);
        assert_eq!(coarsened(&app), None);
        let plain = app.world().get::<SdfData>(piped).unwrap().grid;

        let mut grids = switch(&mut app, true);
        grids.retain(|&voxelized| voxelized != plain);
        assert_eq!(grids, [grid]);
        assert_eq!(coarsened(&app), Some(known));
        assert!(read_back(app.world(), piped) == result);
    }
}

/// A step switched faster than its runs finish ends as it does when switched slowly, however
/// far the round of fitting and the run it leaves behind had got: they are of other steps.
#[test]
fn a_step_switched_quickly_ends_as_one_switched_slowly() {
    let mut app = headless_app();
    app.insert_resource(BrickBudget(2500 * BRICK_BYTES));
    let script = add_script(&mut app, SLABS);
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    let switch = |app: &mut App, on: bool| {
        edit_pipeline(app, &pipeline, |p| p.steps[0].enabled = on);
    };
    let outcome = |app: &App| {
        let world = app.world();
        let grid = world.get::<SdfData>(piped).unwrap().grid;
        (grid, world.get::<Coarsened>(piped).copied())
    };
    let on = outcome(&app);
    assert!(on.1.is_some());
    switch(&mut app, false);
    settle(&mut app, piped, "the step to be switched off");
    let off = outcome(&app);
    assert_eq!(off.1, None);

    for frames in 0..12 {
        for (last, expected) in [(true, on), (false, off)] {
            // From settled on `last`, away and back.
            switch(&mut app, last);
            settle(&mut app, piped, "the step to be switched");
            switch(&mut app, !last);
            for _ in 0..frames {
                app.update();
            }
            switch(&mut app, last);
            settle(&mut app, piped, "the step to be switched back");
            assert_eq!(outcome(&app), expected, "{last} after {frames} frames");
        }
    }
}

/// Values put back and forth that one grid holds do not voxelize the mesh again, though
/// each alone would have less room.
#[test]
fn values_one_grid_holds_do_not_voxelize_the_mesh_again() {
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let step = PipelineStep::new(script).with_values([("amount", 0.2)]);
    let pipeline = add_pipeline(&mut app, vec![step]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    let set = |app: &mut App, amount: f64| {
        edit_pipeline(app, &pipeline, |p| {
            p.steps[0].script_mut().unwrap().values = vec![("amount".into(), amount)];
        });
        settle_counting_grids(app, piped, "the value to be set")
    };
    let small = app.world().get::<SdfData>(piped).unwrap().grid;
    set(&mut app, 0.3);
    let large = app.world().get::<SdfData>(piped).unwrap().grid;
    assert!(large.resolution.cmpgt(small.resolution).all());
    for amount in [0.2, 0.3, 0.2] {
        assert_eq!(set(&mut app, amount), [large], "at {amount}");
        assert!(is_offset(app.world(), piped, amount as f32));
    }
}

/// Steps switched to from heavier ones the mesh was coarsened for run at the resolution set,
/// where they fit, though only just.
#[test]
fn steps_that_only_just_fit_are_not_kept_coarse_after_heavier_ones() {
    let app_with = |budget: u32| {
        let mut app = headless_app();
        app.insert_resource(BrickBudget(u64::from(budget) * BRICK_BYTES));
        let script = add_script(&mut app, OFFSET);
        let step = PipelineStep::new(script).with_values([("amount", 0.8)]);
        let pipeline = add_pipeline(&mut app, vec![step]);
        let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
        (app, pipeline, piped)
    };
    let coarsened =
        |app: &App, piped: Entity| app.world().get::<Coarsened>(piped).map(|c| c.bricks);
    // The bricks the step takes, from a budget it does not fit in.
    let (app, _, piped) = app_with(3000);
    let bricks = coarsened(&app, piped).expect("the step takes more than the budget");

    // Just enough for it.
    let (mut app, pipeline, piped) = app_with(bricks + bricks / 50);
    assert_eq!(coarsened(&app, piped), None);
    let heavier = add_script(&mut app, SLABS);
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps.push(PipelineStep::new(heavier));
    });
    settle(&mut app, piped, "the heavier step to run");
    assert!(coarsened(&app, piped).is_some());

    let mut switch = |first: bool, second: bool| {
        edit_pipeline(&mut app, &pipeline, |p| {
            p.steps[0].enabled = first;
            p.steps[1].enabled = second;
        });
        settle(&mut app, piped, "the steps to be switched");
        coarsened(&app, piped)
    };
    assert_eq!(switch(true, false), None);
    assert!(switch(true, true).is_some());
    assert_eq!(switch(true, false), None);
}

/// Steps coarsened to fit are voxelized finely again once the budget is larger, and stay so
/// when switched off and on.
#[test]
fn a_larger_budget_restores_the_resolution_at_once() {
    let mut app = headless_app();
    app.insert_resource(BrickBudget(2500 * BRICK_BYTES));
    let slabs = add_script(&mut app, SLABS);
    let same = add_script(&mut app, OFFSET);
    let same = PipelineStep::new(same).with_values([("amount", 0.0)]);
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(slabs), same]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    let switch = |app: &mut App, on: bool| {
        edit_pipeline(app, &pipeline, |p| p.steps[0].enabled = on);
        settle(app, piped, "the step to be switched");
    };
    switch(&mut app, false);
    switch(&mut app, true);
    assert!(app.world().get::<Coarsened>(piped).is_some());

    app.insert_resource(BrickBudget::default());
    settle(&mut app, piped, "the steps to be fitted again");
    assert_eq!(app.world().get::<Coarsened>(piped), None);
    switch(&mut app, false);
    switch(&mut app, true);
    assert_eq!(app.world().get::<Coarsened>(piped), None);
}

/// Steps never run before that take more than the budget are voxelized once, where they
/// fit, rather than at the resolution set to find that they do not.
#[test]
fn new_steps_past_the_budget_voxelize_the_mesh_once() {
    let mut app = headless_app();
    app.insert_resource(BrickBudget(2500 * BRICK_BYTES));
    let script = add_script(&mut app, SLABS);
    let mut step = PipelineStep::new(script);
    step.enabled = false;
    let pipeline = add_pipeline(&mut app, vec![step]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    let plain = app.world().get::<SdfData>(piped).unwrap().grid;

    edit_pipeline(&mut app, &pipeline, |p| p.steps[0].enabled = true);
    let mut grids = settle_counting_grids(&mut app, piped, "the step to run");
    grids.retain(|&voxelized| voxelized != plain);
    assert_eq!(grids.len(), 1, "{grids:?}");
    assert!(app.world().get::<Coarsened>(piped).is_some());
}

/// A value dragged is still shown as it goes, however fast it changes, though the mesh must
/// be voxelized again on the way: it is there for the steps to run on throughout.
#[test]
fn a_value_dragged_is_shown_as_it_goes() {
    for frames_each in [1, 4] {
        let mut app = headless_app();
        let script = add_script(&mut app, OFFSET);
        let step = PipelineStep::new(script).with_values([("amount", 0.0)]);
        let pipeline = add_pipeline(&mut app, vec![step]);
        let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
        let (mut last, mut unshown, mut longest) = (None, 0, 0);
        for change in 0..30 {
            let amount = 0.04 * f64::from(change);
            edit_pipeline(&mut app, &pipeline, |p| {
                p.steps[0].script_mut().unwrap().values = vec![("amount".into(), amount)];
            });
            for _ in 0..frames_each {
                super::update(&mut app);
            }
            let sdf = app.world().get::<SdfData>(piped).unwrap().sdf.clone();
            unshown = if last.as_ref() == Some(&sdf) {
                unshown + 1
            } else {
                0
            };
            longest = longest.max(unshown);
            last = Some(sdf);
        }
        assert!(
            longest <= 8,
            "{longest} changes unshown, {frames_each} frames each"
        );
    }
}

/// Steps whose runs take a few more bricks than their corners show, near the budget, are not
/// voxelized as finely as the corners would have it each time a value changes.
#[test]
fn detail_the_corners_miss_does_not_voxelize_the_mesh_twice_a_change() {
    let app_with = |budget: u32| {
        let mut app = headless_app();
        app.insert_resource(BrickBudget(u64::from(budget) * BRICK_BYTES));
        // Tunnels too thin for a cell's corners to see.
        let script = add_script(
            &mut app,
            "override x: f32 = 0.0;
             fn sdf(p: vec3<f32>, d: f32) -> f32 {
                 let q = abs(p.xz - vec2<f32>(0.06 + x, 0.06));
                 let tunnel = fract(q * 3.0) / 3.0;
                 return select(d, -d, length(tunnel) < 0.03 && max(q.x, q.y) < 0.8);
             }",
        );
        let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
        let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
        (app, pipeline, piped)
    };
    let coarsened = |app: &App, piped: Entity| app.world().get::<Coarsened>(piped).copied();
    // What the corners show, from a forecast that does not fit.
    let (app, _, piped) = app_with(1000);
    let counted = coarsened(&app, piped).expect("more than the budget").bricks;

    let (mut app, pipeline, piped) = app_with(counted + 1);
    assert!(
        coarsened(&app, piped).is_some(),
        "the run took no more than {counted}"
    );
    for x in [0.001, 0.002, 0.003] {
        edit_pipeline(&mut app, &pipeline, |p| {
            p.steps[0].script_mut().unwrap().values = vec![("x".into(), x)];
        });
        let grids = settle_counting_grids(&mut app, piped, "the value to be set");
        assert_eq!(grids.len(), 1, "at {x}: {grids:?}");
    }
}

/// Tunnels all through the mesh, `width` in radius, `across` to a unit: thin ones take more bricks than their
/// cells' corners show.
const TUNNELS: &str = "
    override width: f32 = 0.03;
    override across: f32 = 6.0;
    fn sdf(p: vec3<f32>, d: f32) -> f32 {
        let q = fract((p - vec3<f32>(0.06)) * across) / across;
        let tunnels = min(length(q.xy), min(length(q.yz), length(q.zx)));
        return select(d, -d, tunnels < width);
    }
";

/// An app allowed `budget` bricks, in which a sphere has just been given [`TUNNELS`] of
/// `width`.
fn tunnelled(budget: u32, width: f64) -> (App, Handle<Pipeline>, Entity) {
    let mut app = headless_app();
    app.insert_resource(BrickBudget(u64::from(budget) * BRICK_BYTES));
    let script = add_script(&mut app, TUNNELS);
    let step = PipelineStep::new(script).with_values([("width", width)]);
    let pipeline = add_pipeline(&mut app, vec![step]);
    let piped = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    app.world_mut()
        .entity_mut(piped)
        .insert(SdfPipeline::new(pipeline.clone()));
    (app, pipeline, piped)
}

/// The bricks [`TUNNELS`] of `width` are counted to take, from a budget they do not fit in.
fn tunnels_counted(width: f64) -> u32 {
    let (mut app, _, piped) = tunnelled(1000, width);
    settle(&mut app, piped, "the tunnels to run");
    let coarsened = app.world().get::<Coarsened>(piped);
    coarsened.expect("more than the budget").bricks
}

/// Steps with detail the corners miss had the mesh coarsened; once a value takes that detail
/// away it is as fine as set again, though the forecast for the value still expected it.
#[test]
fn detail_taken_away_gives_the_resolution_back() {
    // Just enough for no tunnels.
    let plain = tunnels_counted(0.0);
    let (mut app, pipeline, piped) = tunnelled(plain + plain / 50, 0.03);
    settle(&mut app, piped, "the tunnels to run");
    assert!(app.world().get::<Coarsened>(piped).is_some());
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].script_mut().unwrap().values = vec![("width".into(), 0.0)];
    });
    settle(&mut app, piped, "the tunnels to be taken away");
    assert_eq!(app.world().get::<Coarsened>(piped), None);
}

/// Detail that coarse voxels show to take fewer bricks than finer ones do has the mesh
/// voxelized finer and back once, not on every change.
#[test]
fn detail_coarse_voxels_hide_does_not_voxelize_the_mesh_back_and_forth() {
    let values = |change: u32| {
        let width = 0.018 + 0.00001 * f64::from(change);
        [("width", width), ("across", 10.0)]
    };
    let app_with = |budget: u32| {
        let mut app = headless_app();
        app.insert_resource(BrickBudget(u64::from(budget) * BRICK_BYTES));
        let script = add_script(&mut app, TUNNELS);
        let step = PipelineStep::new(script).with_values(values(0));
        let pipeline = add_pipeline(&mut app, vec![step]);
        let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
        (app, pipeline, piped)
    };
    let (app, _, piped) = app_with(800);
    let counted = app.world().get::<Coarsened>(piped).copied();
    let counted = counted.expect("more than the budget").bricks;

    let (mut app, pipeline, piped) = app_with(counted + counted / 50);
    let grids: Vec<usize> = (1..=4)
        .map(|change| {
            edit_pipeline(&mut app, &pipeline, |p| {
                p.steps[0].script_mut().unwrap().values = values(change)
                    .map(|(name, value)| (name.into(), value))
                    .into();
            });
            settle_counting_grids(&mut app, piped, "the width to be set").len()
        })
        .collect();
    let back_and_forth = grids.iter().filter(|&&grids| grids > 1).count();
    assert!(back_and_forth <= 1, "grids for each change: {grids:?}");
}

/// A budget raised at any point about when a run is found to take more than the last allowed
/// ends as if it had been that all along: the run dropped is made again.
#[test]
fn a_budget_raised_as_a_run_is_dropped_shows_it() {
    // The forecast fits, and the run does not.
    let counted = tunnels_counted(0.03);
    let mut fine = None;
    for frames in 0..10 {
        let (mut app, _, piped) = tunnelled(counted + counted / 50, 0.03);
        update_until(&mut app, "the mesh to be voxelized", |world| {
            (world.get::<VoxelizedSdf>(piped)).is_some_and(VoxelizedSdf::is_voxelized)
        });
        for _ in 0..frames {
            super::update(&mut app);
        }
        app.insert_resource(BrickBudget::default());
        settle(&mut app, piped, "the tunnels to run with the larger budget");
        assert_eq!(app.world().get::<Coarsened>(piped), None, "{frames} frames");
        let result = read_back(app.world(), piped);
        let fine = fine.get_or_insert_with(|| result.clone());
        assert!(*fine == result, "raised after {frames} frames");
    }
}

/// An entity whose pipeline is removed has its mesh back as fine as set, though its steps
/// had it coarser.
#[test]
fn removing_the_pipeline_restores_the_resolution() {
    let mut app = headless_app();
    app.insert_resource(BrickBudget(2500 * BRICK_BYTES));
    let script = add_script(&mut app, SLABS);
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    let coarse = app.world().get::<SdfData>(piped).unwrap().grid.voxel_size;
    app.world_mut().entity_mut(piped).remove::<SdfPipeline>();
    update_until(&mut app, "the mesh to be voxelized finely", |world| {
        world.get::<Coarsened>(piped).is_none()
            && world.get::<SdfData>(piped).unwrap().grid.voxel_size < coarse
            && is_offset(world, piped, 0.0)
    });
}

/// A mesh with no size is given up as one that cannot be voxelized, not asked about for ever.
#[test]
fn a_mesh_with_no_size_is_given_up() {
    let mut app = headless_app();
    let point = Triangle3d::new(Vec3::ONE, Vec3::ONE, Vec3::ONE)
        .mesh()
        .build();
    let point = spawn_mesh(&mut app, point);
    let pipeline = add_pipeline(&mut app, Vec::new());
    app.world_mut()
        .entity_mut(point)
        .insert(SdfPipeline::new(pipeline));
    update_until(&mut app, "the mesh to be given up", |world| {
        world.get::<VoxelizeTargetMarker>(point).is_none()
    });
}

/// A value dragged that outgrows the grid has the grid follow it: what is shown is not cut
/// off at the grid it started on until the drag ends.
#[test]
fn a_grid_follows_a_value_dragged_past_it() {
    for frames_each in [1, 3, 5] {
        let mut app = headless_app();
        let script = add_script(&mut app, OFFSET);
        let step = PipelineStep::new(script).with_values([("amount", 0.0)]);
        let pipeline = add_pipeline(&mut app, vec![step]);
        let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
        let mut grids = Vec::new();
        for change in 0..120 / frames_each {
            let amount = 1.2 * f64::from(change * frames_each) / 120.0;
            edit_pipeline(&mut app, &pipeline, |p| {
                p.steps[0].script_mut().unwrap().values = vec![("amount".into(), amount)];
            });
            for _ in 0..frames_each {
                super::update(&mut app);
            }
            grids.push(app.world().get::<SdfData>(piped).unwrap().grid);
        }
        grids.dedup();
        assert!(
            grids.len() >= 4,
            "{} grids shown, a change every {frames_each} frames",
            grids.len()
        );
        let last = grids.last().unwrap();
        assert!(last.min.x < -1.4, "{last:?}, for a sphere grown to 2.2");
    }
}

/// Steps whose corners show all their bricks are not voxelized coarser for detail the steps
/// before them had: they get the resolution they would alone.
#[test]
fn steps_after_finer_ones_are_as_fine_as_alone() {
    let app_with = |first: Option<&str>, budget: u32| {
        let mut app = headless_app();
        app.insert_resource(BrickBudget(u64::from(budget) * BRICK_BYTES));
        let offset = add_script(&mut app, OFFSET);
        let step = PipelineStep::new(offset).with_values([("amount", 0.8)]);
        let before = first.map(|first| PipelineStep::new(add_script(&mut app, first)));
        let steps = vec![before.unwrap_or_else(|| step.clone())];
        let pipeline = add_pipeline(&mut app, steps);
        let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
        edit_pipeline(&mut app, &pipeline, |p| p.steps = vec![step]);
        settle(&mut app, piped, "the offset to run");
        app.world().get::<Coarsened>(piped).copied()
    };
    let bricks = app_with(None, 3000).expect("more than the budget").bricks;
    let just_enough = bricks + bricks / 50;
    assert_eq!(app_with(None, just_enough), None);
    // Pits in the surface too thin for a cell's corners to see.
    let pits = "fn sdf(p: vec3<f32>, d: f32) -> f32 {
        let q = fract((p.xz - vec2<f32>(0.06)) * 3.0) / 3.0;
        return select(d, -d, length(q) < 0.03 && d < 0.0);
    }";
    assert_eq!(app_with(Some(pits), just_enough), None);
}

/// Another budget has bricks counted again, not the result looked at again: a side found cut
/// by its runs, which no look saw, stays cut.
#[test]
fn a_side_found_cut_stays_cut_under_another_budget() {
    let mut app = headless_app();
    // Endless, and too thin for the looks.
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

/// A mesh voxelized deep for its first step has no more than its surface's band again once
/// the pipeline is removed.
#[test]
fn removing_the_pipeline_takes_back_the_meshs_band() {
    let mut app = headless_app();
    let shell = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return max(d, -d - 0.6); }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(shell)]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    let band = |world: &World| world.get::<VoxelizedSdf>(piped).map(VoxelizedSdf::band);
    assert!(band(app.world()).unwrap().inside > 0.0);
    app.world_mut().entity_mut(piped).remove::<SdfPipeline>();
    update_until(&mut app, "the mesh to be voxelized again", |world| {
        band(world) == Some(MeshBand::default()) && is_offset(world, piped, 0.0)
    });
}

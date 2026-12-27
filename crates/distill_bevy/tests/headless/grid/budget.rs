//! Tests voxelizing meshes coarser when their steps need too many bricks. The mesh should be as
//! fine as the budget allows, and should not be voxelized more often than necessary to find that
//! out.

use bevy::prelude::*;
use distill_bevy::{
    BRICK_BYTES, BrickBudget, Coarsened, Pipeline, PipelineStep, SdfData, SdfPipeline, VoxelizedSdf,
};

use crate::{
    OFFSET, add_pipeline, add_script, edit_pipeline, headless_app, is_computed, is_offset,
    piped_sphere, read_back, set_values, settle, settle_counting_grids, spawn_sphere, status,
    step_with, update, update_until,
};
use test_tag::tag;

/// The resolution follows the number of bricks that the steps need. If a step needs more than
/// the budget, the mesh is voxelized coarser. When the step is switched off, the mesh alone
/// fits, and is voxelized again at the resolution that is set.
#[test]
fn the_resolution_follows_the_bricks_the_steps_need() {
    let mut app = headless_app();
    // This is more than the sphere's surface takes at the resolution of the tests. It is less
    // than the slabs take, which go through every cell of the box around the sphere, without
    // touching the grid's faces.
    app.insert_resource(BrickBudget(2500 * BRICK_BYTES));
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let q = abs(p) - vec3<f32>(1.0);
             let inside = length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
             return max(abs(fract(p.x * 8.0) - 0.5) / 8.0 - 0.01, inside);
         }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    let piped = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    app.world_mut()
        .entity_mut(piped)
        .insert(SdfPipeline::new(pipeline.clone()));
    let voxel_size = |world: &World| world.get::<SdfData>(piped).unwrap().grid.voxel_size;
    // This is the mesh alone, at the resolution that is set.
    edit_pipeline(&mut app, &pipeline, |p| p.steps[0].enabled = false);
    update_until(&mut app, "the mesh to be voxelized", |world| {
        is_computed(world, piped) && status(world, piped).is_settled()
    });
    let fine = voxel_size(app.world());
    // This works every time that the steps need it, and not only the first time.
    for _ in 0..2 {
        edit_pipeline(&mut app, &pipeline, |p| p.steps[0].enabled = true);
        update_until(&mut app, "the steps to coarsen the mesh", |world| {
            world.get::<Coarsened>(piped).is_some()
                && status(world, piped).is_settled()
                && voxel_size(world) > fine
        });

        edit_pipeline(&mut app, &pipeline, |p| p.steps[0].enabled = false);
        update_until(&mut app, "the mesh to be voxelized finely again", |world| {
            world.get::<Coarsened>(piped).is_none()
                && status(world, piped).is_settled()
                && voxel_size(world) == fine
        });
    }
}

/// If the room alone makes a mesh's voxels coarser, it is coarsened for its bricks starting from
/// there, so the room does not count twice. Once the bricks fit, the mesh gets back the
/// resolution that its room allows.
#[test]
fn room_and_bricks_do_not_coarsen_a_mesh_twice_over() {
    let mut app = headless_app();
    app.insert_resource(BrickBudget(1000 * BRICK_BYTES));
    // Balls far out on every side need room, and slabs in the box around the mesh need bricks.
    let script = add_script(
        &mut app,
        "override slabs: f32 = 0.0;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             let far = min(length(p - vec3<f32>(3.5)), length(p + vec3<f32>(3.5))) - 0.5;
             let q = abs(p) - vec3<f32>(1.0);
             let inside = length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
             let cut = max(abs(fract(p.x * 8.0) - 0.5) / 8.0 - 0.01, inside);
             return min(far, select(d, cut, slabs > 0.0));
         }",
    );
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    let mut settled = |slabs: f64| {
        set_values(&mut app, &pipeline, 0, &[("slabs", slabs)]);
        update_until(&mut app, "the pipeline to settle", |world| {
            status(world, piped).is_settled()
        });
        let grid = app.world().get::<SdfData>(piped).unwrap().grid;
        (
            grid.voxel_size,
            app.world().get::<Coarsened>(piped).copied(),
        )
    };
    let (roomy, coarsened) = settled(0.0);
    assert_eq!(coarsened, None);
    let (cut, coarsened) = settled(1.0);
    let coarsened = coarsened.expect("the slabs take more than the budget");
    // The mesh is as coarse as its bricks need, which goes with the square of the resolution,
    // and only slightly coarser.
    let needed = (coarsened.bricks as f32 / coarsened.most as f32).sqrt();
    assert!(
        cut > roomy && cut < roomy * needed * 1.3,
        "{cut} from {roomy}, for {coarsened:?}"
    );
    assert_eq!(settled(0.0), (roomy, None));
}

/// Slabs through every cell of a box larger than the sphere. Both the room and the resolution
/// that the mesh needs change with them.
const SLABS: &str = "
    fn sdf(p: vec3<f32>, d: f32) -> f32 {
        let q = abs(p) - vec3<f32>(1.5);
        let inside = length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
        return max(abs(fract(p.x * 8.0) - 0.5) / 8.0 - 0.01, inside);
    }
";

/// A step that needs a coarser mesh has it voxelized once each time it is switched on, at the
/// right resolution. The result is the same however often the step is switched off and on.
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

/// If a step is switched faster than its runs finish, the end result is the same as if it were
/// switched slowly. The round of fitting and the run that it leaves behind are for other steps,
/// however far they had got.
#[tag(slow)]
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
            // Start settled on `last`, then switch away and back.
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

/// If the mesh was coarsened for heavy steps and is then given lighter ones, they run at the
/// resolution that is set, even if they only just fit.
#[tag(slow)]
#[test]
fn steps_that_only_just_fit_are_not_kept_coarse_after_heavier_ones() {
    let app_with = |budget: u32| {
        let mut app = headless_app();
        app.insert_resource(BrickBudget(u64::from(budget) * BRICK_BYTES));
        let step = step_with(&mut app, OFFSET, &[("amount", 0.8)]);
        let pipeline = add_pipeline(&mut app, vec![step]);
        let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
        (app, pipeline, piped)
    };
    let coarsened =
        |app: &App, piped: Entity| app.world().get::<Coarsened>(piped).map(|c| c.bricks);
    // This finds how many bricks the step takes, using a budget that it does not fit in.
    let (app, _, piped) = app_with(3000);
    let bricks = coarsened(&app, piped).expect("the step takes more than the budget");

    // This is just enough for the step.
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

/// If the mesh was coarsened so that its steps fit, it is voxelized finely again once the budget
/// is larger. It stays fine when the steps are switched off and on.
#[tag(slow)]
#[test]
fn a_larger_budget_restores_the_resolution_at_once() {
    let mut app = headless_app();
    app.insert_resource(BrickBudget(2500 * BRICK_BYTES));
    let slabs = add_script(&mut app, SLABS);
    let same = step_with(&mut app, OFFSET, &[("amount", 0.0)]);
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

/// If new steps take more than the budget, the mesh is voxelized once, at a resolution where
/// they fit. It is not first voxelized at the resolution that is set, only to find that they do
/// not.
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

/// These steps are near the budget, and their runs take slightly more bricks than their corners
/// show. The mesh must not be voxelized too finely, as the corners alone would suggest, each
/// time a value changes.
#[tag(slow)]
#[test]
fn detail_the_corners_miss_does_not_voxelize_the_mesh_twice_a_change() {
    let app_with = |budget: u32| {
        let mut app = headless_app();
        app.insert_resource(BrickBudget(u64::from(budget) * BRICK_BYTES));
        // Tunnels that are too thin for a cell's corners to see.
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
    // This is what the corners show, from a forecast that does not fit.
    let (app, _, piped) = app_with(1000);
    let counted = coarsened(&app, piped).expect("more than the budget").bricks;

    let (mut app, pipeline, piped) = app_with(counted + 1);
    assert!(
        coarsened(&app, piped).is_some(),
        "the run took no more than {counted}"
    );
    for x in [0.001, 0.002, 0.003] {
        set_values(&mut app, &pipeline, 0, &[("x", x)]);
        let grids = settle_counting_grids(&mut app, piped, "the value to be set");
        assert_eq!(grids.len(), 1, "at {x}: {grids:?}");
    }
}

/// Tunnels all through the mesh, with a radius of `width` and `across` of them per unit. Thin
/// ones take more bricks than the corners of their cells show.
const TUNNELS: &str = "
    override width: f32 = 0.03;
    override across: f32 = 6.0;
    fn sdf(p: vec3<f32>, d: f32) -> f32 {
        let q = fract((p - vec3<f32>(0.06)) * across) / across;
        let tunnels = min(length(q.xy), min(length(q.yz), length(q.zx)));
        return select(d, -d, tunnels < width);
    }
";

/// An app with a budget of `budget` bricks, in which a sphere has just been given [`TUNNELS`]
/// with this `width`.
fn tunnelled(budget: u32, width: f64) -> (App, Handle<Pipeline>, Entity) {
    let mut app = headless_app();
    app.insert_resource(BrickBudget(u64::from(budget) * BRICK_BYTES));
    let step = step_with(&mut app, TUNNELS, &[("width", width)]);
    let pipeline = add_pipeline(&mut app, vec![step]);
    let piped = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    app.world_mut()
        .entity_mut(piped)
        .insert(SdfPipeline::new(pipeline.clone()));
    (app, pipeline, piped)
}

/// The number of bricks counted for [`TUNNELS`] with this `width`, using a budget that they do
/// not fit in.
fn tunnels_counted(width: f64) -> u32 {
    let (mut app, _, piped) = tunnelled(1000, width);
    settle(&mut app, piped, "the tunnels to run");
    let coarsened = app.world().get::<Coarsened>(piped);
    coarsened.expect("more than the budget").bricks
}

/// The mesh was coarsened because the steps have detail that the corners miss. If a new value
/// removes that detail, the mesh is as fine as set again, even though the forecast for that
/// value still expected the detail.
#[test]
fn detail_taken_away_gives_the_resolution_back() {
    // This is just enough for the mesh without tunnels.
    let plain = tunnels_counted(0.0);
    let (mut app, pipeline, piped) = tunnelled(plain + plain / 50, 0.03);
    settle(&mut app, piped, "the tunnels to run");
    assert!(app.world().get::<Coarsened>(piped).is_some());
    set_values(&mut app, &pipeline, 0, &[("width", 0.0)]);
    settle(&mut app, piped, "the tunnels to be taken away");
    assert_eq!(app.world().get::<Coarsened>(piped), None);
}

/// This detail takes fewer bricks on coarse voxels than on finer ones. The mesh may be voxelized
/// finer and back once because of that, but not on every change.
#[tag(slow)]
#[test]
fn detail_coarse_voxels_hide_does_not_voxelize_the_mesh_back_and_forth() {
    let values = |change: u32| {
        let width = 0.018 + 0.00001 * f64::from(change);
        [("width", width), ("across", 10.0)]
    };
    let app_with = |budget: u32| {
        let mut app = headless_app();
        app.insert_resource(BrickBudget(u64::from(budget) * BRICK_BYTES));
        let step = step_with(&mut app, TUNNELS, &values(0));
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
            set_values(&mut app, &pipeline, 0, &values(change));
            settle_counting_grids(&mut app, piped, "the width to be set").len()
        })
        .collect();
    let back_and_forth = grids.iter().filter(|&&grids| grids > 1).count();
    assert!(back_and_forth <= 1, "grids for each change: {grids:?}");
}

/// The budget is raised around the time when a run is found to take more bricks than were
/// allowed. Whenever exactly that happens, the result is the same as if the budget had always
/// been that large: the run that was dropped is repeated.
#[tag(slow)]
#[test]
fn a_budget_raised_as_a_run_is_dropped_shows_it() {
    // The forecast fits this budget, but the run does not.
    let counted = tunnels_counted(0.03);
    let mut fine = None;
    for frames in 0..10 {
        let (mut app, _, piped) = tunnelled(counted + counted / 50, 0.03);
        update_until(&mut app, "the mesh to be voxelized", |world| {
            (world.get::<VoxelizedSdf>(piped)).is_some_and(VoxelizedSdf::is_voxelized)
        });
        for _ in 0..frames {
            update(&mut app);
        }
        app.insert_resource(BrickBudget::default());
        settle(&mut app, piped, "the tunnels to run with the larger budget");
        assert_eq!(app.world().get::<Coarsened>(piped), None, "{frames} frames");
        let result = read_back(app.world(), piped);
        let fine = fine.get_or_insert_with(|| result.clone());
        assert!(*fine == result, "raised after {frames} frames");
    }
}

/// If an entity's pipeline is removed, its mesh is as fine as set again, even if the steps had
/// made it coarser.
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

/// The corners show all the bricks of these steps, so the mesh is not voxelized coarser because
/// of detail in the steps before them. They get the same resolution as they would alone.
#[tag(slow)]
#[test]
fn steps_after_finer_ones_are_as_fine_as_alone() {
    let app_with = |first: Option<&str>, budget: u32| {
        let mut app = headless_app();
        app.insert_resource(BrickBudget(u64::from(budget) * BRICK_BYTES));
        let step = step_with(&mut app, OFFSET, &[("amount", 0.8)]);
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
    // Pits in the surface that are too thin for a cell's corners to see.
    let pits = "fn sdf(p: vec3<f32>, d: f32) -> f32 {
        let q = fract((p.xz - vec2<f32>(0.06)) * 3.0) / 3.0;
        return select(d, -d, length(q) < 0.03 && d < 0.0);
    }";
    assert_eq!(app_with(Some(pits), just_enough), None);
}

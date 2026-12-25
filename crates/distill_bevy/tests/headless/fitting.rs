//! Grids fitted to steps as those change: no more often than they must be, never behind a
//! value for long, and given back with the pipeline.

use bevy::prelude::*;
use distill_bevy::{
    MeshBand, PipelineStep, SdfData, SdfPipeline, VoxelizeTargetMarker, VoxelizedSdf,
};

use super::{
    OFFSET, add_pipeline, add_script, edit_pipeline, headless_app, is_offset, piped_sphere,
    settle_counting_grids, spawn_mesh, update, update_until,
};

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
                update(&mut app);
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
                update(&mut app);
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

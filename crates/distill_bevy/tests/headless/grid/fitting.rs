//! Tests fitting grids to steps while the steps change. The mesh must not be voxelized more
//! often than necessary, the grid must not lag behind a value for long, and everything must be
//! given back when the pipeline is removed.

use bevy::prelude::*;
use distill_bevy::{
    MeshBand, PipelineStep, SdfData, SdfPipeline, VoxelResolution, VoxelizeTargetMarker,
    VoxelizedSdf,
};

use crate::{
    OFFSET, add_pipeline, add_script, headless_app, is_offset, piped_sphere, set_values,
    settle_counting_grids, spawn_mesh, step_with, update, update_until,
};
use test_tag::tag;

/// If one grid has room for several values, switching between them does not voxelize the mesh
/// again, even though each value alone would get less room.
#[tag(slow)]
#[test]
fn values_one_grid_holds_do_not_voxelize_the_mesh_again() {
    let mut app = headless_app();
    let step = step_with(&mut app, OFFSET, &[("amount", 0.2)]);
    let pipeline = add_pipeline(&mut app, vec![step]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    let set = |app: &mut App, amount: f64| {
        set_values(app, &pipeline, 0, &[("amount", amount)]);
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

/// A value that is being dragged is shown along the way, however fast it changes, even if the
/// mesh has to be voxelized again in the meantime. The mesh is always there for the steps to run
/// on.
#[tag(slow)]
#[test]
fn a_value_dragged_is_shown_as_it_goes() {
    for frames_each in [1, 4] {
        let mut app = headless_app();
        // Small enough that the work takes about the same number of frames on any GPU. A larger
        // grid's work is spread over more frames the slower the GPU is, and this test counts them.
        app.insert_resource(VoxelResolution(64));
        let step = step_with(&mut app, OFFSET, &[("amount", 0.0)]);
        let pipeline = add_pipeline(&mut app, vec![step]);
        let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
        let (mut last, mut unshown, mut longest) = (None, 0, 0);
        for change in 0..30 {
            let amount = 0.04 * f64::from(change);
            set_values(&mut app, &pipeline, 0, &[("amount", amount)]);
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

/// A mesh with no size cannot be voxelized. It is given up, and not asked about forever.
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

/// If a dragged value outgrows the grid, the grid follows it. What is shown is not cut off at
/// the original grid until the drag ends.
#[tag(slow, real_gpu)]
#[test]
fn a_grid_follows_a_value_dragged_past_it() {
    for frames_each in [1, 3, 5] {
        let mut app = headless_app();
        let step = step_with(&mut app, OFFSET, &[("amount", 0.0)]);
        let pipeline = add_pipeline(&mut app, vec![step]);
        let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
        let mut grids = Vec::new();
        for change in 0..120 / frames_each {
            let amount = 1.2 * f64::from(change * frames_each) / 120.0;
            set_values(&mut app, &pipeline, 0, &[("amount", amount)]);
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

/// If a mesh was voxelized deep for its first step, it only holds its surface's band again once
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

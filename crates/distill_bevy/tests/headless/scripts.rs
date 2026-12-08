//! Scripts run as one-step pipelines on voxelized spheres, checked against the same sphere
//! voxelized without one.

use bevy::prelude::*;
use distill_bevy::{Pipeline, PipelineStatus, PipelineStep, ScriptSource, Scripts, SdfPipeline};

use super::{
    OFFSET, add_pipeline, add_script, assert_offset, edit_pipeline, has_gpu, headless_app,
    is_offset, spheres, update, update_until,
};

/// A sphere running `step` as its pipeline's only step, beside a plain one.
fn one_step(app: &mut App, step: PipelineStep) -> (Entity, Entity, Handle<Pipeline>) {
    let pipeline = add_pipeline(app, vec![step]);
    let (plain, piped) = spheres(app, SdfPipeline::new(pipeline.clone()));
    (plain, piped, pipeline)
}

fn step_error(world: &World, entity: Entity) -> bool {
    world
        .get::<PipelineStatus>(entity)
        .unwrap()
        .step_error(0)
        .is_some()
}

#[test]
fn a_script_runs_on_the_voxelized_mesh() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (plain, piped, _) = one_step(&mut app, PipelineStep::new(script));
    assert_offset(app.world(), plain, piped, 0.25);
}

#[test]
fn values_set_parameters_and_changing_them_reruns() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let step = PipelineStep::new(script).with_values([("amount", 0.5)]);
    let (plain, piped, pipeline) = one_step(&mut app, step);
    assert_offset(app.world(), plain, piped, 0.5);

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].values = vec![("amount".into(), 0.1)];
    });
    update_until(&mut app, "the new value to apply", |world| {
        is_offset(world, plain, piped, 0.1)
    });
}

/// Values the script cannot take are reported, and the step passes its input through.
#[test]
fn bad_values_pass_the_input_through() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (plain, piped, pipeline) = one_step(&mut app, PipelineStep::new(script));

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].values = vec![("amout".into(), 0.1)];
    });
    update_until(&mut app, "the bad value to be reported", |world| {
        step_error(world, piped) && is_offset(world, plain, piped, 0.0)
    });
}

/// Changing the script's source, as saving its file does, runs the new version.
#[test]
fn editing_the_script_reruns_it() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (plain, piped, _) = one_step(&mut app, PipelineStep::new(script.clone()));

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = OFFSET.replace("0.25", "0.5");
    update_until(&mut app, "the edited script to run", |world| {
        is_offset(world, plain, piped, 0.5)
    });
}

/// A version that does not compile is reported, and the last one that did keeps running.
#[test]
fn a_broken_edit_keeps_the_last_version() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (plain, piped, _) = one_step(&mut app, PipelineStep::new(script.clone()));

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = OFFSET.replace("d - amount", "d -");
    update_until(&mut app, "the compile error to be reported", |world| {
        world
            .resource::<Scripts>()
            .get(&script)
            .is_some_and(|compiled| compiled.error().is_some())
    });
    for _ in 0..3 {
        update(&mut app);
    }
    assert_offset(app.world(), plain, piped, 0.25);
}

/// A script that never compiled passes its input through, and says why.
#[test]
fn a_script_that_never_compiles_passes_the_input_through() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d -; }",
    );
    let (plain, piped, _) = one_step(&mut app, PipelineStep::new(script));
    assert!(step_error(app.world(), piped));
    assert_offset(app.world(), plain, piped, 0.0);
}

/// A script removed while a step still names it gives way to the step's input, rather than
/// leaving its last result with nothing to say why.
#[test]
fn removing_the_script_asset_passes_the_input_through() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (plain, piped, _) = one_step(&mut app, PipelineStep::new(script.clone()));

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .remove(&script);
    update_until(&mut app, "the voxelized mesh to return", |world| {
        step_error(world, piped) && is_offset(world, plain, piped, 0.0)
    });
}

/// The examples load from `.distill.wesl` files through the script loader, not Bevy's
/// shader loader, which claims plain `.wesl`.
#[test]
fn an_example_script_loads_from_its_file() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = app
        .world()
        .resource::<AssetServer>()
        .load("scripts/offset.distill.wesl");
    let (plain, piped, _) = one_step(&mut app, PipelineStep::new(script));
    // The example's default.
    assert_offset(app.world(), plain, piped, 0.05);
}

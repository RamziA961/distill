//! Tests scripts, run as pipelines with a single step on voxelized spheres. The results are
//! compared with the voxelized sphere that they started from.

use bevy::prelude::*;
use distill_bevy::{Pipeline, PipelineStatus, PipelineStep, ScriptSource, Scripts, SdfPipeline};

use super::{
    OFFSET, add_pipeline, add_script, assert_offset, headless_app, is_offset, piped_sphere,
    set_values, step_with, take_amount_out, update, update_until,
};

/// A sphere whose pipeline has `step` as its only step.
fn one_step(app: &mut App, step: PipelineStep) -> (Entity, Handle<Pipeline>) {
    let pipeline = add_pipeline(app, vec![step]);
    let piped = piped_sphere(app, SdfPipeline::new(pipeline.clone()));
    (piped, pipeline)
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
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (piped, _) = one_step(&mut app, PipelineStep::new(script));
    assert_offset(app.world(), piped, 0.25);
}

#[test]
fn values_set_parameters_and_changing_them_reruns() {
    let mut app = headless_app();
    let step = step_with(&mut app, OFFSET, &[("amount", 0.5)]);
    let (piped, pipeline) = one_step(&mut app, step);
    assert_offset(app.world(), piped, 0.5);

    set_values(&mut app, &pipeline, 0, &[("amount", 0.1)]);
    update_until(&mut app, "the new value to apply", |world| {
        is_offset(world, piped, 0.1)
    });
}

/// If a parameter has no value, this is reported and the step passes its input through.
#[test]
fn a_missing_value_passes_the_input_through() {
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (piped, pipeline) = one_step(&mut app, PipelineStep::new(script));

    take_amount_out(&mut app, &pipeline, 0);
    update_until(&mut app, "the missing value to be reported", |world| {
        step_error(world, piped) && is_offset(world, piped, 0.0)
    });
}

/// If the script's source changes, as when its file is saved, the new version runs.
#[test]
fn editing_the_script_reruns_it() {
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (piped, _) = one_step(&mut app, PipelineStep::new(script.clone()));

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = OFFSET.replace("0.25", "0.5");
    update_until(&mut app, "the edited script to run", |world| {
        is_offset(world, piped, 0.5)
    });
}

/// If a new version does not compile, this is reported and the last version that did compile
/// keeps running.
#[test]
fn a_broken_edit_keeps_the_last_version() {
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (piped, _) = one_step(&mut app, PipelineStep::new(script.clone()));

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
    assert_offset(app.world(), piped, 0.25);
}

/// A script that never compiled passes its input through, and says why.
#[test]
fn a_script_that_never_compiles_passes_the_input_through() {
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d -; }",
    );
    let (piped, _) = one_step(&mut app, PipelineStep::new(script));
    assert!(step_error(app.world(), piped));
    assert_offset(app.world(), piped, 0.0);
}

/// If a script is removed while a step still refers to it, the step passes its input through.
/// Otherwise its last result would stay, with nothing to explain why.
#[test]
fn removing_the_script_asset_passes_the_input_through() {
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (piped, _) = one_step(&mut app, PipelineStep::new(script.clone()));

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .remove(&script);
    update_until(&mut app, "the voxelized mesh to return", |world| {
        step_error(world, piped) && is_offset(world, piped, 0.0)
    });
}

/// The examples are loaded from `.distill.wesl` files by the script loader. Bevy's own shader
/// loader handles plain `.wesl` files.
#[test]
fn an_example_script_loads_from_its_file() {
    let mut app = headless_app();
    let script = app
        .world()
        .resource::<AssetServer>()
        .load("scripts/offset.distill.wesl");
    let (piped, _) = one_step(&mut app, PipelineStep::new(script));
    // This is the default value of the example.
    assert_offset(app.world(), piped, 0.05);
}

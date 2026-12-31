//! Tests scripts, run as pipelines with a single step on voxelized spheres. The results are
//! compared with the voxelized sphere that they started from.

use bevy::prelude::*;
use distill_bevy::{
    Pipeline, PipelineStatus, PipelineStep, ScriptModules, ScriptSource, Scripts, SdfPipeline,
};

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

/// If a parameter has no value, this is reported and the model stays as it was.
#[test]
fn a_missing_value_leaves_the_model_as_it_was() {
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (piped, pipeline) = one_step(&mut app, PipelineStep::new(script));

    take_amount_out(&mut app, &pipeline, 0);
    update_until(&mut app, "the missing value to be reported", |world| {
        step_error(world, piped)
    });
    assert_offset(app.world(), piped, 0.25);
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

/// If a new version does not compile, this is reported and the model stays as it was.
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

/// Without a version of the steps that worked, there is only the mesh that they start from.
#[test]
fn a_script_that_never_compiles_leaves_the_mesh() {
    let mut app = headless_app();
    let script = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d -; }",
    );
    let (piped, _) = one_step(&mut app, PipelineStep::new(script));
    assert!(step_error(app.world(), piped));
    assert_offset(app.world(), piped, 0.0);
}

/// If a script is removed while a step still refers to it, the step is broken, and says so.
#[test]
fn removing_the_script_asset_breaks_the_step() {
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (piped, _) = one_step(&mut app, PipelineStep::new(script.clone()));

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .remove(&script);
    update_until(&mut app, "the step to be broken", |world| {
        step_error(world, piped)
    });
    assert_offset(app.world(), piped, 0.25);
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

fn settled(world: &World, entity: Entity) -> bool {
    let status = world.get::<PipelineStatus>(entity).unwrap();
    status.is_settled()
}

/// Grows the shape by a parameter of a module.
const BY_MODULE: &str = "
    import object::sizes::amount;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }
";

fn set_module(app: &mut App, modules: &Handle<ScriptModules>, text: &str) {
    let mut assets = app.world_mut().resource_mut::<Assets<ScriptModules>>();
    let mut modules = assets.get_mut(modules).unwrap();
    modules.0.insert("sizes".into(), text.into());
}

/// A change of a module runs the steps that use it again. While it does not compile, the model stays
/// as it was, but only if a step uses it.
#[test]
fn a_step_follows_the_module_it_imports() {
    let mut app = headless_app();
    let sizes = |amount: &str| format!("override amount: f32 = {amount};");
    let world = app.world_mut();
    let mut assets = world.resource_mut::<Assets<ScriptModules>>();
    let texts = [("sizes".to_string(), sizes("0.25"))].into();
    let modules = assets.add(ScriptModules(texts));
    let add = |app: &mut App, text: &str| {
        let source = ScriptSource::new(text).with_modules(modules.clone());
        let mut sources = app.world_mut().resource_mut::<Assets<ScriptSource>>();
        PipelineStep::new(sources.add(source))
    };
    let uses = add(&mut app, BY_MODULE);
    let (piped, _) = one_step(&mut app, uses);
    let does_not = add(&mut app, OFFSET);
    let (other, _) = one_step(&mut app, does_not);
    assert_offset(app.world(), piped, 0.25);

    set_module(&mut app, &modules, &sizes("0.5"));
    update(&mut app);
    assert!(!settled(app.world(), piped), "it is not compiled yet");
    update_until(&mut app, "the new value to apply", |world| {
        is_offset(world, piped, 0.5) && settled(world, piped)
    });
    set_module(&mut app, &modules, &sizes("0.1 +"));
    update_until(&mut app, "the module's mistake to be reported", |world| {
        step_error(world, piped) && settled(world, piped)
    });
    for _ in 0..3 {
        update(&mut app);
    }
    assert_offset(app.world(), piped, 0.5);
    assert!(!step_error(app.world(), other));
    set_module(&mut app, &modules, &sizes("0.1"));
    update_until(&mut app, "the mended module to apply", |world| {
        is_offset(world, piped, 0.1) && settled(world, piped)
    });
    assert_offset(app.world(), other, 0.25);
}

/// The mistake would otherwise not be known yet when everything seems to be done.
#[test]
fn modules_that_no_step_uses_are_compiled_before_it_is_settled() {
    let mut app = headless_app();
    let mut assets = app.world_mut().resource_mut::<Assets<ScriptModules>>();
    let modules = assets.add(ScriptModules::default());
    let (piped, _) = one_step(
        &mut app,
        PipelineStep::built_in(distill_core::object::Operation::TrueDistances),
    );
    update_until(&mut app, "the step to run", |world| settled(world, piped));
    set_module(&mut app, &modules, "fn wrong( {");
    update(&mut app);
    assert!(!settled(app.world(), piped), "it is not compiled yet");
    update_until(&mut app, "the module to compile", |world| {
        settled(world, piped)
    });
    let scripts = app.world().resource::<Scripts>();
    assert!(scripts.modules(&modules).unwrap().error("sizes").is_some());
}

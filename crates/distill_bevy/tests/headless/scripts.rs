//! Scripts run on voxelized spheres, checked against the same sphere voxelized without one.

use bevy::prelude::*;
use distill_bevy::{ScriptSource, ScriptStatus, Scripts, SdfScript};

use super::{has_gpu, headless_app, is_computed, read_back, spawn_sphere, update, update_until};

const OFFSET: &str = "
    override amount: f32 = 0.25;
    fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - amount; }
";

/// Two copies of the same sphere, one plain and one running `script`, both computed.
fn spheres(app: &mut App, script: SdfScript) -> (Entity, Entity) {
    let plain = spawn_sphere(app, Vec3::ZERO, 1.0);
    let scripted = spawn_sphere(app, Vec3::ZERO, 1.0);
    app.world_mut().entity_mut(scripted).insert(script);
    update_until(app, "both spheres to be computed", |world| {
        is_computed(world, plain) && is_computed(world, scripted)
    });
    (plain, scripted)
}

fn add_script(app: &mut App, text: &str) -> Handle<ScriptSource> {
    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .add(ScriptSource::new(text))
}

/// Whether the scripted SDF is the plain one minus `amount` at every voxel.
fn is_offset(world: &World, plain: Entity, scripted: Entity, amount: f32) -> bool {
    let (plain, scripted) = (read_back(world, plain), read_back(world, scripted));
    plain
        .iter()
        .zip(&scripted)
        .all(|(p, s)| (p - amount - s).abs() <= 1e-6)
}

fn assert_offset(world: &World, plain: Entity, scripted: Entity, amount: f32) {
    let (plain, scripted) = (read_back(world, plain), read_back(world, scripted));
    for (i, (p, s)) in plain.iter().zip(&scripted).enumerate() {
        assert!(
            (p - amount - s).abs() <= 1e-6,
            "voxel {i}: {s}, expected {p} - {amount}"
        );
    }
}

#[test]
fn a_script_runs_on_the_voxelized_mesh() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (plain, scripted) = spheres(&mut app, SdfScript::new(script));
    assert_offset(app.world(), plain, scripted, 0.25);
}

#[test]
fn values_set_parameters_and_changing_them_reruns() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let mut step = SdfScript::new(script);
    step.values = vec![("amount".into(), 0.5)];
    let (plain, scripted) = spheres(&mut app, step);
    assert_offset(app.world(), plain, scripted, 0.5);

    app.world_mut()
        .get_mut::<SdfScript>(scripted)
        .unwrap()
        .values = vec![("amount".into(), 0.1)];
    update_until(&mut app, "the new value to apply", |world| {
        is_offset(world, plain, scripted, 0.1)
    });
}

/// Values the script cannot take are reported, and the SDF keeps its last result.
#[test]
fn bad_values_keep_the_last_result() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (plain, scripted) = spheres(&mut app, SdfScript::new(script));

    app.world_mut()
        .get_mut::<SdfScript>(scripted)
        .unwrap()
        .values = vec![("amout".into(), 0.1)];
    update_until(&mut app, "the bad value to be reported", |world| {
        world
            .get::<ScriptStatus>(scripted)
            .unwrap()
            .error()
            .is_some()
    });
    assert_offset(app.world(), plain, scripted, 0.25);
}

/// Changing the script's source, as saving its file does, runs the new version.
#[test]
fn editing_the_script_reruns_it() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (plain, scripted) = spheres(&mut app, SdfScript::new(script.clone()));

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = OFFSET.replace("0.25", "0.5");
    update_until(&mut app, "the edited script to run", |world| {
        is_offset(world, plain, scripted, 0.5)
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
    let (plain, scripted) = spheres(&mut app, SdfScript::new(script.clone()));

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
    assert_offset(app.world(), plain, scripted, 0.25);
}

#[test]
fn removing_the_script_restores_the_voxelized_mesh() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (plain, scripted) = spheres(&mut app, SdfScript::new(script));

    app.world_mut().entity_mut(scripted).remove::<SdfScript>();
    update_until(&mut app, "the voxelized mesh to return", |world| {
        is_offset(world, plain, scripted, 0.0)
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
    let (plain, scripted) = spheres(&mut app, SdfScript::new(script));
    // The example's default.
    assert_offset(app.world(), plain, scripted, 0.05);
}

/// A script that cannot run the first time still leaves an SDF: the voxelized mesh.
#[test]
fn bad_values_on_the_first_run_show_the_voxelized_mesh() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let mut step = SdfScript::new(script);
    step.values = vec![("amout".into(), 0.1)];
    let (plain, scripted) = spheres(&mut app, step);
    assert!(
        app.world()
            .get::<ScriptStatus>(scripted)
            .unwrap()
            .error()
            .is_some()
    );
    assert_offset(app.world(), plain, scripted, 0.0);
}

/// A script removed while an entity still names it gives way to the voxelized mesh,
/// rather than leaving its last result with nothing to say why.
#[test]
fn removing_the_script_asset_restores_the_voxelized_mesh() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let (plain, scripted) = spheres(&mut app, SdfScript::new(script.clone()));

    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .remove(&script);
    update_until(&mut app, "the voxelized mesh to return", |world| {
        is_offset(world, plain, scripted, 0.0)
    });
}

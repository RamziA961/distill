//! Pipelines of several steps: chaining, rerunning from the step that changed, steps that
//! pass their input through, the preview, and loading from a file.

use bevy::{
    prelude::*,
    render::renderer::{RenderDevice, RenderQueue},
};
use distill_bevy::{
    FieldAt, Pipeline, PipelineStatus, PipelineStep, ScriptSource, SdfData, SdfPipeline,
};

use super::{
    OFFSET, add_pipeline, add_script, assert_offset, edit_pipeline, has_gpu, headless_app,
    is_computed, is_offset, read_back, spawn_sphere, spheres, update, update_until,
};

/// A sphere running two offset steps, by `first` then by `second`, beside a plain one.
fn two_offsets(app: &mut App, first: f64, second: f64) -> (Entity, Entity, Handle<Pipeline>) {
    let script = add_script(app, OFFSET);
    let pipeline = add_pipeline(
        app,
        vec![
            PipelineStep::new(script.clone()).with_values([("amount", first)]),
            PipelineStep::new(script).with_values([("amount", second)]),
        ],
    );
    let (plain, piped) = spheres(app, SdfPipeline::new(pipeline.clone()));
    (plain, piped, pipeline)
}

fn status(world: &World, entity: Entity) -> &PipelineStatus {
    world.get::<PipelineStatus>(entity).unwrap()
}

/// Whether the last run the main world heard of started at `step`. The GPU may have written
/// the result a frame before the main world hears, so tests wait for both.
fn ran_from(world: &World, entity: Entity, step: usize) -> bool {
    status(world, entity).last_run_from() == Some(step)
}

#[test]
fn each_step_reads_what_the_one_before_wrote() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let (plain, piped, _) = two_offsets(&mut app, 0.25, 0.5);
    assert_offset(app.world(), plain, piped, 0.75);
    assert_eq!(status(app.world(), piped).last_run_from(), Some(0));
}

/// The same script runs in both steps; each keeps its own values.
#[test]
fn changing_a_later_step_reruns_from_it() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let (plain, piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[1].values = vec![("amount".into(), 0.1)];
    });
    update_until(&mut app, "the second step to rerun", |world| {
        ran_from(world, piped, 1) && is_offset(world, plain, piped, 0.35)
    });

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].values = vec![("amount".into(), 0.0)];
    });
    update_until(&mut app, "both steps to rerun", |world| {
        ran_from(world, piped, 0) && is_offset(world, plain, piped, 0.1)
    });
}

#[test]
fn a_step_switched_off_passes_its_input_through() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let (plain, piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);

    edit_pipeline(&mut app, &pipeline, |p| p.steps[0].enabled = false);
    update_until(&mut app, "the first step to be skipped", |world| {
        is_offset(world, plain, piped, 0.5)
    });
    edit_pipeline(&mut app, &pipeline, |p| p.steps[1].enabled = false);
    update_until(&mut app, "both steps to be skipped", |world| {
        is_offset(world, plain, piped, 0.0)
    });
}

/// A step that cannot run is reported, passes its input through, and the steps after it
/// still run.
#[test]
fn steps_after_one_that_cannot_run_still_run() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let (plain, piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].values = vec![("amout".into(), 0.1)];
    });
    update_until(&mut app, "the first step to pass its input", |world| {
        is_offset(world, plain, piped, 0.5)
    });
    let status = status(app.world(), piped);
    assert!(status.step_error(0).is_some());
    assert!(status.step_error(1).is_none());
}

#[test]
fn adding_and_removing_steps_reruns_from_where_they_change() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let (plain, piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    let script = add_script(&mut app, OFFSET);

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps
            .push(PipelineStep::new(script).with_values([("amount", 0.125)]));
    });
    update_until(&mut app, "the added step to run", |world| {
        ran_from(world, piped, 2) && is_offset(world, plain, piped, 0.875)
    });

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps.remove(0);
    });
    update_until(&mut app, "the steps to rerun without the first", |world| {
        ran_from(world, piped, 0) && is_offset(world, plain, piped, 0.625)
    });
}

/// The preview can show any step's output; export keeps reading the last step's.
#[test]
fn the_preview_shows_the_chosen_step() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let (plain, piped, _) = two_offsets(&mut app, 0.25, 0.5);
    let sdf = |world: &World| {
        let sdf = world.get::<SdfData>(piped).unwrap();
        (sdf.sdf.clone(), sdf.preview.clone())
    };
    let (result, preview) = sdf(app.world());
    assert_eq!(preview, result, "the last step by default");

    app.world_mut()
        .get_mut::<SdfPipeline>(piped)
        .unwrap()
        .preview = Some(0);
    update_until(&mut app, "the preview to change", |world| {
        sdf(world).1 != result
    });
    assert_eq!(sdf(app.world()).0, result);
    assert_offset(app.world(), plain, piped, 0.75);

    app.world_mut()
        .get_mut::<SdfPipeline>(piped)
        .unwrap()
        .preview = None;
    update_until(&mut app, "the preview to return", |world| {
        sdf(world).1 == result
    });
}

/// Each step's result, and the voxelized mesh, can be read back as well as the pipeline's.
#[test]
fn each_steps_field_reads_back() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let (plain, piped, _) = two_offsets(&mut app, 0.25, 0.5);
    assert_offset(app.world(), plain, piped, 0.75);
    let world = app.world();
    let read = |at| {
        world
            .get::<SdfData>(piped)
            .unwrap()
            .read_back_at(
                at,
                world.resource::<RenderDevice>(),
                world.resource::<RenderQueue>(),
            )
            .map(Result::unwrap)
    };
    assert_eq!(world.get::<SdfData>(piped).unwrap().steps(), 2);
    let plain = read_back(world, plain);
    for (at, amount) in [
        (FieldAt::Source, 0.0),
        (FieldAt::Step(0), 0.25),
        (FieldAt::Step(1), 0.75),
        (FieldAt::Result, 0.75),
    ] {
        let values = read(at).unwrap();
        for (p, s) in plain.iter().zip(&values) {
            assert!(
                (p - amount - s).abs() <= 1e-5,
                "{at:?}: {s}, expected {p} - {amount}"
            );
        }
    }
    assert!(read(FieldAt::Step(2)).is_none());
}

/// Without steps, the SDF is the voxelized mesh.
#[test]
fn an_empty_pipeline_gives_the_voxelized_mesh() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let pipeline = add_pipeline(&mut app, Vec::new());
    let (plain, piped) = spheres(&mut app, SdfPipeline::new(pipeline));
    assert_offset(app.world(), plain, piped, 0.0);
}

#[test]
fn removing_the_pipeline_restores_the_voxelized_mesh() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let (plain, piped, _) = two_offsets(&mut app, 0.25, 0.5);

    app.world_mut().entity_mut(piped).remove::<SdfPipeline>();
    update_until(&mut app, "the voxelized mesh to return", |world| {
        is_offset(world, plain, piped, 0.0)
    });
}

/// The example pipeline loads from its file, with its scripts.
#[test]
fn an_example_pipeline_loads_from_its_file() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let pipeline = app
        .world()
        .resource::<AssetServer>()
        .load("pipelines/grow_and_ripple.pipeline.ron");
    let plain = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    let piped = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    app.world_mut()
        .entity_mut(piped)
        .insert(SdfPipeline::new(pipeline));
    update_until(&mut app, "the pipeline to run", |world| {
        is_computed(world, plain)
            && is_computed(world, piped)
            && status(world, piped).last_run_from().is_some()
    });
    let status = status(app.world(), piped);
    assert!(status.error().is_none());
    assert!((0..2).all(|step| status.step_error(step).is_none()));
    // Grown and rippled, so no longer the plain sphere.
    let (plain, piped) = (read_back(app.world(), plain), read_back(app.world(), piped));
    assert!(plain.iter().zip(&piped).any(|(p, s)| (p - s).abs() > 0.01));
}

fn is_settled(world: &mut World, entity: Entity) -> bool {
    status(world, entity).is_settled()
}

/// A changed value unsettles the pipeline until its rerun is done; settled, the SDF is the
/// new one.
#[test]
fn the_pipeline_settles_once_a_change_has_run() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let (plain, piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    update_until(&mut app, "the pipeline to settle", |world| {
        is_settled(world, piped)
    });

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[1].values = vec![("amount".into(), 0.1)];
    });
    update(&mut app);
    assert!(
        !is_settled(app.world_mut(), piped),
        "settled before the change ran"
    );
    update_until(&mut app, "the change to settle", |world| {
        is_settled(world, piped)
    });
    assert_offset(app.world(), plain, piped, 0.35);
}

/// An edited script runs its last version until the edit compiles, so the pipeline is not
/// settled until the edit has compiled and run.
#[test]
fn an_edited_script_unsettles_the_pipeline_until_it_has_compiled_and_run() {
    if !has_gpu() {
        return;
    }
    let mut app = headless_app();
    let (plain, piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    update_until(&mut app, "the pipeline to settle", |world| {
        is_settled(world, piped)
    });

    let script = app
        .world()
        .resource::<Assets<Pipeline>>()
        .get(&pipeline)
        .unwrap()
        .steps[0]
        .script
        .clone();
    app.world_mut()
        .resource_mut::<Assets<ScriptSource>>()
        .get_mut(&script)
        .unwrap()
        .text = OFFSET.replace("d - amount", "d - 2.0 * amount");
    update(&mut app);
    assert!(
        !is_settled(app.world_mut(), piped),
        "settled before the edit compiled"
    );
    update_until(&mut app, "the edit to settle", |world| {
        is_settled(world, piped)
    });
    // Both steps run the edited script: twice 0.25, then twice 0.5.
    assert_offset(app.world(), plain, piped, 1.5);
}

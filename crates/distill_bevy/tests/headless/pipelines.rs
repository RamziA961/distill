//! Tests pipelines with several steps: how steps follow each other, how they run again after a
//! change, steps that pass their input through, the preview, and loading from a file.

use bevy::{
    prelude::*,
    render::{
        RenderApp,
        renderer::{RenderDevice, RenderQueue},
    },
};
use distill_bevy::{
    FieldAt, Pipeline, PipelineStatus, PipelineStep, SdfData, SdfPipeline, SparseFields, StepError,
    VoxelResolution,
};
use distill_core::object::Operation;
use distill_gpu::ScriptBuildError;

use super::{
    OFFSET, UNCHANGED, add_pipeline, add_script, assert_offset, edit_pipeline, edit_script,
    headless_app, is_offset, offset_by, piped_sphere, read_back, read_back_at, set_values, status,
    step_with, take_amount_out, try_read_back_at, update, update_until,
};
use test_tag::tag;

/// Slabs across x, an eighth of a unit apart. They put surface in every cell of a grid around
/// the unit sphere.
const SLABS: &str =
    "fn sdf(p: vec3<f32>, d: f32) -> f32 { return abs(fract(p.x * 8.0) - 0.5) / 8.0 - 0.01; }";

/// A sphere with two offset steps, the first by `first` and the second by `second`.
fn two_offsets(app: &mut App, first: f64, second: f64) -> (Entity, Handle<Pipeline>) {
    let steps = [first, second].map(|amount| step_with(app, OFFSET, &[("amount", amount)]));
    let pipeline = add_pipeline(app, steps.into());
    let piped = piped_sphere(app, SdfPipeline::new(pipeline.clone()));
    (piped, pipeline)
}

#[test]
fn each_step_reads_what_the_one_before_wrote() {
    let mut app = headless_app();
    let (piped, _) = two_offsets(&mut app, 0.25, 0.5);
    assert_offset(app.world(), piped, 0.75);
}

#[tag(slow)]
#[test]
fn changing_a_step_reruns_the_pipeline() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);

    // These values reach about equally far, so the grid keeps its room and the mesh is not
    // voxelized again.
    set_values(&mut app, &pipeline, 1, &[("amount", 0.4)]);
    update_until(&mut app, "the second step's change to run", |world| {
        is_offset(world, piped, 0.65)
    });
    set_values(&mut app, &pipeline, 0, &[("amount", 0.15)]);
    update_until(&mut app, "the first step's change to run", |world| {
        is_offset(world, piped, 0.55)
    });
}

#[tag(slow)]
#[test]
fn a_step_switched_off_passes_its_input_through() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);

    edit_pipeline(&mut app, &pipeline, |p| p.steps[0].enabled = false);
    update_until(&mut app, "the first step to be skipped", |world| {
        is_offset(world, piped, 0.5)
    });
    edit_pipeline(&mut app, &pipeline, |p| p.steps[1].enabled = false);
    update_until(&mut app, "both steps to be skipped", |world| {
        is_offset(world, piped, 0.0)
    });
}

/// Previews the output of the step number `step`, or the result if it is `None`.
fn show_step(app: &mut App, piped: Entity, step: Option<usize>) {
    let mut pipeline = app.world_mut().get_mut::<SdfPipeline>(piped).unwrap();
    pipeline.preview = step;
}

/// Waits until the pipeline has settled with the steps `broken`.
fn settle_broken(app: &mut App, piped: Entity, broken: &[usize]) {
    update_until(app, "the pipeline to settle", |world| {
        let status = status(world, piped);
        status.is_settled() && status.broken().eq(broken.iter().copied())
    });
}

/// While a step is broken, no other change shows either. All of them do once it is mended.
#[test]
fn the_model_stays_as_it_was_while_a_step_is_broken() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    settle_broken(&mut app, piped, &[]);

    take_amount_out(&mut app, &pipeline, 0);
    settle_broken(&mut app, piped, &[0]);
    let now = status(app.world(), piped);
    assert!(now.is_older());
    assert!(now.step_error(0).is_some() && now.step_error(1).is_none());
    set_values(&mut app, &pipeline, 1, &[("amount", 0.4)]);
    settle_broken(&mut app, piped, &[0]);
    assert_offset(app.world(), piped, 0.75);

    // A step that is switched off is not in the way.
    edit_pipeline(&mut app, &pipeline, |p| p.steps[0].enabled = false);
    settle_broken(&mut app, piped, &[]);
    assert!(!status(app.world(), piped).is_older());
    assert_offset(app.world(), piped, 0.4);
}

/// The same for a step whose script no longer compiles, though an earlier version of it did.
#[test]
fn a_script_that_does_not_compile_holds_back_the_other_steps() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    settle_broken(&mut app, piped, &[]);

    edit_script(&mut app, &pipeline, 0, |text| {
        text.replace("d - amount", "d -")
    });
    set_values(&mut app, &pipeline, 1, &[("amount", 0.4)]);
    settle_broken(&mut app, piped, &[0]);
    assert_offset(app.world(), piped, 0.75);
    edit_script(&mut app, &pipeline, 0, |text| {
        text.replace("d -", "d - amount")
    });
    settle_broken(&mut app, piped, &[]);
    assert_offset(app.world(), piped, 0.65);
}

/// The model still has two steps after a broken one is put before them. The previewed step is then one
/// that the model does not have, so the preview stays as it was as well.
#[test]
fn a_broken_step_that_is_added_changes_nothing() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    show_step(&mut app, piped, Some(0));
    settle_broken(&mut app, piped, &[]);
    let shown = |app: &App| {
        let sdf = app.world().get::<SdfData>(piped).unwrap();
        (sdf.preview.clone(), sdf.previewed, sdf.steps())
    };
    let before = shown(&app);
    assert_eq!(before.1, FieldAt::Step(0));

    let broken = step_with(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d -; }",
        &[],
    );
    edit_pipeline(&mut app, &pipeline, |p| p.steps.insert(0, broken));
    show_step(&mut app, piped, Some(2));
    settle_broken(&mut app, piped, &[0]);
    assert_offset(app.world(), piped, 0.75);
    assert!(shown(&app) == before, "the preview changed");

    // The result can always be shown.
    show_step(&mut app, piped, None);
    settle_broken(&mut app, piped, &[0]);
    assert_eq!(shown(&app).1, FieldAt::Result);
}

/// Another step can be previewed while one is broken. That choice is kept if a step is added then.
/// Built-in steps that change places are not taken for each other.
#[test]
fn the_preview_can_change_while_a_step_is_broken() {
    let mut app = headless_app();
    let offset = step_with(&mut app, OFFSET, &[("amount", 0.25)]);
    let operations = [Operation::TrueDistances, Operation::RemoveCrumbs];
    let mut steps = vec![offset];
    steps.extend(operations.map(PipelineStep::built_in));
    let pipeline = add_pipeline(&mut app, steps);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    settle_broken(&mut app, piped, &[]);
    take_amount_out(&mut app, &pipeline, 0);
    settle_broken(&mut app, piped, &[0]);
    let previewed = |app: &App| app.world().get::<SdfData>(piped).unwrap().previewed;

    show_step(&mut app, piped, Some(1));
    settle_broken(&mut app, piped, &[0]);
    assert_eq!(previewed(&app), FieldAt::Step(1));

    edit_pipeline(&mut app, &pipeline, |p| p.steps.swap(1, 2));
    show_step(&mut app, piped, Some(2));
    settle_broken(&mut app, piped, &[0]);
    assert_eq!(previewed(&app), FieldAt::Step(1));
}

/// While the grid is replaced, the previewed step stays the same one.
#[test]
fn a_new_grid_keeps_the_previewed_step() {
    let mut app = headless_app();
    let (piped, _) = two_offsets(&mut app, 0.25, 0.5);
    show_step(&mut app, piped, Some(0));
    settle_broken(&mut app, piped, &[]);
    let before = app.world().get::<SdfData>(piped).unwrap().grid;
    (app.world_mut())
        .resource_mut::<distill_bevy::VoxelResolution>()
        .0 /= 2;
    update_until(&mut app, "the new grid", |world| {
        let sdf = world.get::<SdfData>(piped).unwrap();
        assert_eq!(sdf.previewed, FieldAt::Step(0));
        sdf.grid != before && is_settled(world, piped)
    });
}

/// The mesh is voxelized on another grid here, so the steps that last worked have to run again.
#[tag(slow)]
#[test]
fn the_last_working_steps_run_again_on_a_new_grid() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    settle_broken(&mut app, piped, &[]);
    take_amount_out(&mut app, &pipeline, 0);
    settle_broken(&mut app, piped, &[0]);

    let before = app.world().get::<SdfData>(piped).unwrap().grid;
    app.world_mut()
        .resource_mut::<distill_bevy::VoxelResolution>()
        .0 /= 2;
    update_until(&mut app, "the new grid", |world| {
        world
            .get::<SdfData>(piped)
            .is_some_and(|sdf| sdf.grid != before)
            && status(world, piped).is_settled()
    });
    assert_offset(app.world(), piped, 0.75);
}

/// If nothing has to run again, the status still follows the steps.
#[test]
fn a_steps_error_follows_it_when_nothing_runs_again() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    take_amount_out(&mut app, &pipeline, 0);
    edit_pipeline(&mut app, &pipeline, |p| p.steps[1].enabled = false);
    let errors = |world: &World| [0, 1].map(|step| status(world, piped).step_error(step).is_some());
    update_until(&mut app, "the first step to fail", |world| {
        errors(world) == [true, false]
    });

    edit_pipeline(&mut app, &pipeline, |p| p.steps.swap(0, 1));
    update_until(&mut app, "the error to move with its step", |world| {
        errors(world) == [false, true]
    });
    edit_pipeline(&mut app, &pipeline, |p| p.steps[1].enabled = false);
    update_until(&mut app, "the step switched off to fail no more", |world| {
        errors(world) == [false, false]
    });
}

/// The GPU refuses the first step if its array has no elements, which is only found when it is
/// built. No step runs then, until the value is one that the GPU accepts. If it is refused later,
/// the model stays as it was.
#[test]
fn a_step_the_gpu_refuses_is_broken() {
    let mut app = headless_app();
    let sized = step_with(
        &mut app,
        "override size: u32;
         var<workgroup> scratch: array<f32, size>;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.1 + 0.0 * scratch[0]; }",
        &[("size", 0.0)],
    );
    let offset = step_with(&mut app, OFFSET, &[("amount", 0.15)]);
    let pipeline = add_pipeline(&mut app, vec![sized, offset]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    settle_broken(&mut app, piped, &[0]);
    let now = status(app.world(), piped);
    let refused = now.step_error(0);
    assert!(
        matches!(
            refused,
            Some(StepError::NotBuilt(ScriptBuildError::Refused(_)))
        ),
        "{refused:?}"
    );
    assert!(!now.is_older());
    assert_offset(app.world(), piped, 0.0);

    set_values(&mut app, &pipeline, 0, &[("size", 4.0)]);
    settle_broken(&mut app, piped, &[]);
    assert_offset(app.world(), piped, 0.25);

    set_values(&mut app, &pipeline, 0, &[("size", 0.0)]);
    set_values(&mut app, &pipeline, 1, &[("amount", 0.3)]);
    update_until(&mut app, "the pipeline to settle", |world| {
        // There is nothing to read while the grid is being replaced.
        if try_read_back_at(world, piped, FieldAt::Result).is_some() {
            assert_offset(world, piped, 0.25);
        }
        is_settled(world, piped)
    });
    settle_broken(&mut app, piped, &[0]);
    assert!(status(app.world(), piped).is_older());
    assert_offset(app.world(), piped, 0.25);
}

#[tag(slow)]
#[test]
fn adding_and_removing_steps_reruns_the_pipeline() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    let added = step_with(&mut app, OFFSET, &[("amount", -0.125)]);

    // This step shrinks the shape. The grid then keeps its room and the mesh is not voxelized
    // again, which would run every step again.
    edit_pipeline(&mut app, &pipeline, |p| p.steps.push(added));
    update_until(&mut app, "the added step to run", |world| {
        is_offset(world, piped, 0.625)
    });

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps.remove(0);
    });
    update_until(&mut app, "the steps to rerun without the first", |world| {
        is_offset(world, piped, 0.375)
    });
}

/// The preview can show the output of any step. Export still reads the output of the last step.
#[test]
fn the_preview_shows_the_chosen_step() {
    let mut app = headless_app();
    let (piped, _) = two_offsets(&mut app, 0.25, 0.5);
    let sdf = |world: &World| {
        let sdf = world.get::<SdfData>(piped).unwrap();
        (sdf.sdf.clone(), sdf.preview.clone())
    };
    let (result, preview) = sdf(app.world());
    assert_eq!(preview, result, "the last step by default");

    show_step(&mut app, piped, Some(0));
    update_until(&mut app, "the preview to change", |world| {
        let (result, preview) = sdf(world);
        preview != result
    });
    assert_offset(app.world(), piped, 0.75);

    show_step(&mut app, piped, None);
    update_until(&mut app, "the preview to return", |world| {
        let (result, preview) = sdf(world);
        preview == result
    });
    assert_offset(app.world(), piped, 0.75);
}

/// The output of each step and the voxelized mesh can be read back, as well as the pipeline's
/// result.
#[tag(readback)]
#[test]
fn each_steps_field_reads_back() {
    let mut app = headless_app();
    let (piped, _) = two_offsets(&mut app, 0.25, 0.5);
    assert_offset(app.world(), piped, 0.75);
    let world = app.world();
    assert_eq!(world.get::<SdfData>(piped).unwrap().steps(), 2);
    let grid = world.get::<SdfData>(piped).unwrap().grid;
    let plain = read_back_at(world, piped, FieldAt::Source);
    for (at, amount) in [
        (FieldAt::Source, 0.0),
        (FieldAt::Step(0), 0.25),
        (FieldAt::Step(1), 0.75),
        (FieldAt::Result, 0.75),
    ] {
        let values = read_back_at(world, piped, at);
        for (p, s) in plain.iter().zip(&values) {
            assert!(
                offset_by(&grid, *p, amount, *s),
                "{at:?}: {s}, expected {p} - {amount}"
            );
        }
    }
    let past_the_last = world.get::<SdfData>(piped).unwrap().read_back_at(
        FieldAt::Step(2),
        world.resource::<RenderDevice>(),
        world.resource::<RenderQueue>(),
    );
    assert!(past_the_last.is_none());
}

/// Without steps, the SDF is the voxelized mesh.
#[test]
fn an_empty_pipeline_gives_the_voxelized_mesh() {
    let mut app = headless_app();
    let pipeline = add_pipeline(&mut app, Vec::new());
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    assert_offset(app.world(), piped, 0.0);
}

#[test]
fn removing_the_pipeline_restores_the_voxelized_mesh() {
    let mut app = headless_app();
    let (piped, _) = two_offsets(&mut app, 0.25, 0.5);

    app.world_mut().entity_mut(piped).remove::<SdfPipeline>();
    update_until(&mut app, "the voxelized mesh to return", |world| {
        is_offset(world, piped, 0.0)
    });
}

fn is_settled(world: &mut World, entity: Entity) -> bool {
    status(world, entity).is_settled()
}

/// After a value changes, the pipeline is not settled until it has run again. Once it is
/// settled, the SDF is the new one.
#[test]
fn the_pipeline_settles_once_a_change_has_run() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    update_until(&mut app, "the pipeline to settle", |world| {
        is_settled(world, piped)
    });

    set_values(&mut app, &pipeline, 1, &[("amount", 0.1)]);
    update(&mut app);
    assert!(
        !is_settled(app.world_mut(), piped),
        "settled before the change ran"
    );
    update_until(&mut app, "the change to settle", |world| {
        is_settled(world, piped)
    });
    assert_offset(app.world(), piped, 0.35);
}

/// When a script is edited, its last version runs until the new one has compiled. The pipeline
/// is therefore not settled until the edit has compiled and run.
#[tag(slow)]
#[test]
fn an_edited_script_unsettles_the_pipeline_until_it_has_compiled_and_run() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    update_until(&mut app, "the pipeline to settle", |world| {
        is_settled(world, piped)
    });

    edit_script(&mut app, &pipeline, 0, |text| {
        text.replace("d - amount", "d - 2.0 * amount")
    });
    update(&mut app);
    assert!(
        !is_settled(app.world_mut(), piped),
        "settled before the edit compiled"
    );
    update_until(&mut app, "the edit to settle", |world| {
        is_settled(world, piped)
    });
    // This is 0.25 twice, and then 0.5.
    assert_offset(app.world(), piped, 1.0);
}

/// The number of fields that the render world holds: the voxelized mesh and the outputs of
/// steps.
fn fields(app: &mut App) -> usize {
    app.sub_app(RenderApp)
        .world()
        .resource::<SparseFields>()
        .len()
}

/// A long pipeline only keeps its result, and not the output of every step. The other outputs
/// are computed again when they are read.
#[test]
fn a_long_pipeline_keeps_few_fields() {
    let mut app = headless_app();
    let steps = (0..8)
        .map(|_| step_with(&mut app, OFFSET, &[("amount", 0.0625)]))
        .collect();
    let pipeline = add_pipeline(&mut app, steps);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    update_until(&mut app, "the pipeline to settle", |world| {
        status(world, piped).is_settled()
    });
    assert_offset(app.world(), piped, 0.5);
    // These are the voxelized mesh and the result. The fields that the steps in between wrote in
    // turn are dropped once the pipeline has settled, one frame later.
    update(&mut app);
    assert_eq!(fields(&mut app), 2);
    let grid = app.world().get::<SdfData>(piped).unwrap().grid;
    let middle = read_back_at(app.world(), piped, FieldAt::Step(3));
    let plain = read_back_at(app.world(), piped, FieldAt::Source);
    assert!(
        plain
            .iter()
            .zip(&middle)
            .all(|(&p, &s)| offset_by(&grid, p, 0.25, s))
    );
}

/// A value is dragged, so that it changes in every frame and each run is asked for before the
/// last one has reported back. The end result must be that of the last value.
fn drag_a_value(app: &mut App) {
    let steps = (0..3)
        .map(|_| step_with(app, OFFSET, &[("amount", 0.125)]))
        .collect();
    let pipeline = add_pipeline(app, steps);
    let piped = piped_sphere(app, SdfPipeline::new(pipeline.clone()));
    for frame in 0..12 {
        // The shape shrinks, so that the grid keeps its room.
        let amount = 0.125 - 0.005 * f64::from(frame);
        set_values(app, &pipeline, 2, &[("amount", amount)]);
        update(app);
    }
    update_until(app, "the dragged value to settle", |world| {
        status(world, piped).is_settled()
    });
    assert_offset(app.world(), piped, 0.25 + 0.125 - 0.055);
}

#[tag(slow)]
#[test]
fn a_value_dragged_every_frame_ends_with_its_last_result() {
    drag_a_value(&mut headless_app());
}

/// The same, but as in the real app: the render world runs one frame behind the main world, so
/// each run reports back another frame later.
#[tag(slow)]
#[test]
fn a_value_dragged_with_pipelined_rendering_ends_with_its_last_result() {
    drag_a_value(&mut crate::pipelined_headless_app());
}

/// Previewing some steps needs no field of their own. The output of the last step is the result,
/// and before any step that runs, it is the voxelized mesh. These are shown right away, without
/// waiting for a run.
#[test]
fn previewing_the_result_or_the_mesh_needs_no_run() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    let preview = |app: &mut App, step: Option<usize>| {
        app.world_mut()
            .get_mut::<SdfPipeline>(piped)
            .unwrap()
            .preview = step;
        update(app);
        let sdf = app.world().get::<SdfData>(piped).unwrap();
        (sdf.preview.clone(), sdf.sdf.clone())
    };
    let (step_0, _) = preview(&mut app, Some(0));
    update_until(&mut app, "step 0 to be shown", |world| {
        world.get::<SdfData>(piped).unwrap().preview != step_0
    });
    let step_0 = app.world().get::<SdfData>(piped).unwrap().preview.clone();
    let (shown, result) = preview(&mut app, Some(1));
    assert_eq!(shown, result);

    // Step 0 is switched off. Previewing it shows the voxelized mesh, and not the result or the
    // field that step 0 had before.
    edit_pipeline(&mut app, &pipeline, |p| p.steps[0].enabled = false);
    update_until(&mut app, "the first step to be skipped", |world| {
        is_offset(world, piped, 0.5)
    });
    let (shown, result) = preview(&mut app, Some(0));
    assert!(shown != result && shown != step_0);
}

/// This step puts surface in every cell, so it takes far more bricks than the sphere that it
/// reads, and more than its first pools hold. It runs again with enough room, and its result has
/// the right value at every voxel near the surface.
#[test]
fn a_step_needing_more_bricks_than_its_input_runs_again_with_room() {
    let mut app = headless_app();
    let script = add_script(&mut app, SLABS);
    let pipeline = add_pipeline(&mut app, vec![PipelineStep::new(script)]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    update_until(&mut app, "the pipeline to settle", |world| {
        status(world, piped).is_settled()
    });
    let grid = app.world().get::<SdfData>(piped).unwrap().grid;
    let values = read_back(app.world(), piped);
    let band = distill_core::BAND_VOXELS * grid.voxel_size;
    let n = grid.resolution;
    for z in 0..n.z {
        for y in 0..n.y {
            for x in 0..n.x {
                let voxel = UVec3::new(x, y, z);
                let p = grid.voxel_center(voxel);
                // In WGSL, fract is x - floor(x). In Rust, it keeps the sign.
                let fract = p.x * 8.0 - (p.x * 8.0).floor();
                let expected = (fract - 0.5).abs() / 8.0 - 0.01;
                if expected.abs() > band {
                    continue;
                }
                let value = values[grid.linear_index(voxel)];
                assert!(
                    (value - expected).abs() <= 1e-3,
                    "voxel {voxel} at {p}: {value}, expected {expected}"
                );
            }
        }
    }
}

/// A tunnel through a sphere is too thin for the corners of any cell to see. It leaks past its
/// bricks further than the extra rounds can follow, as each round only adds the next cell at
/// each end. The status must say so for this step, by its position in the pipeline. It must not
/// say so for the step before it, which is switched off and so has nothing to count.
#[tag(slow)]
#[test]
fn a_step_that_leaks_past_its_bricks_says_so() {
    let mut app = headless_app();
    // This is fine enough for the sphere to be many more cells wide than the rounds can reach.
    app.insert_resource(VoxelResolution(256));
    let off = add_script(&mut app, UNCHANGED);
    let tunnel = step_with(
        &mut app,
        "override x: f32; override z: f32; override width: f32;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return select(d, -d, length(p.xz - vec2<f32>(x, z)) < width);
         }",
        &[("x", 0.0), ("z", 0.0), ("width", 0.0)],
    );
    let mut off = PipelineStep::new(off);
    off.enabled = false;
    let pipeline = add_pipeline(&mut app, vec![off, tunnel]);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    // The tunnel is on the middle voxel of a cell, so that no corner is inside it.
    let grid = app.world().get::<SdfData>(piped).unwrap().grid;
    let first = grid.voxel_center(UVec3::ZERO);
    let middle = (-first / grid.voxel_size).round().as_uvec3() / 8 * 8 + 4;
    let axis = grid.voxel_center(middle);
    set_values(
        &mut app,
        &pipeline,
        1,
        &[
            ("x", f64::from(axis.x)),
            ("z", f64::from(axis.z)),
            ("width", f64::from(1.5 * grid.voxel_size)),
        ],
    );
    update_until(&mut app, "the tunnel's run to be counted", |world| {
        status(world, piped).is_settled() && status(world, piped).leaked(1)
    });
    assert!(!status(app.world(), piped).leaked(0));

    edit_pipeline(&mut app, &pipeline, |p| p.steps[1].enabled = false);
    update_until(&mut app, "the tunnel to be switched off", |world| {
        status(world, piped).is_settled() && !status(world, piped).leaked(1)
    });
}

/// When a mesh is voxelized again, the preview from the old grid stays until that of the new
/// grid is ready. It is then dropped.
#[test]
fn a_resized_grid_leaves_no_field_behind() {
    let mut app = headless_app();
    let (sphere, pipeline) = long_pipeline(&mut app, 3);
    let before = app.world().get::<SdfData>(sphere).unwrap().grid;
    edit_first(&mut app, &pipeline, 0.3);
    app.update();
    update_until(&mut app, "the grid to grow", |world| {
        settled(world, sphere) && world.get::<SdfData>(sphere).unwrap().grid != before
    });
    // What has been dropped is freed a frame or two later.
    for _ in 0..5 {
        update(&mut app);
    }
    let device = app.world().resource::<RenderDevice>().wgpu_device();
    // Not every backend reports how much memory it has allocated.
    let Some(report) = device.generate_allocator_report() else {
        return;
    };
    let pools = report
        .allocations
        .iter()
        .filter(|allocation| allocation.name == "distill brick pool")
        .count();
    assert_eq!(pools, 2, "the voxelized mesh's and the result's");
}

/// A sphere with `steps` offset steps that add nothing, except the first, whose amount
/// `edit_first` can change.
fn long_pipeline(app: &mut App, steps: usize) -> (Entity, Handle<Pipeline>) {
    let steps = (0..steps)
        .map(|_| step_with(app, OFFSET, &[("amount", 0.0)]))
        .collect();
    let pipeline = add_pipeline(app, steps);
    let sphere = piped_sphere(app, SdfPipeline::new(pipeline.clone()));
    (sphere, pipeline)
}

fn edit_first(app: &mut App, pipeline: &Handle<Pipeline>, amount: f64) {
    set_values(app, pipeline, 0, &[("amount", amount)]);
}

fn settled(world: &World, entity: Entity) -> bool {
    world
        .get::<PipelineStatus>(entity)
        .is_some_and(PipelineStatus::is_settled)
}

/// Steps write the same few fields in turn, both in runs and in rough looks. A longer pipeline
/// therefore needs no more GPU memory, even while it runs.
#[tag(slow)]
#[test]
fn a_longer_pipeline_takes_no_more_memory_at_its_peak() {
    let peak = |steps| {
        let mut app = headless_app();
        let (sphere, pipeline) = long_pipeline(&mut app, steps);
        let mut peak = 0;
        for amount in [0.01, 0.02] {
            edit_first(&mut app, &pipeline, amount);
            // The change is noticed in the first frame.
            app.update();
            for frame in 0.. {
                let device = app.world().resource::<RenderDevice>().wgpu_device();
                let report = device.generate_allocator_report()?;
                peak = peak.max(report.total_allocated_bytes);
                if settled(app.world(), sphere) {
                    break;
                }
                assert!(frame < 2000, "the steps never settle");
                // Do not wait for the GPU, because that would immediately free what has been
                // dropped.
                app.update();
            }
        }
        Some(peak)
    };
    // Not every backend reports how much memory it has allocated.
    let (Some(short), Some(long)) = (peak(3), peak(12)) else {
        return;
    };
    assert!(
        long < short + short / 10,
        "3 steps took {short} bytes at their peak, 12 took {long}"
    );
}

/// A run that is spread over several frames never writes a field that is shown. In every frame,
/// what can be read is either the complete last result or the complete new one.
#[tag(slow)]
#[test]
fn a_result_being_replaced_stays_whole() {
    let mut app = headless_app();
    let (sphere, pipeline) = long_pipeline(&mut app, 6);
    // This is within the band that the mesh holds, so the first run is exact.
    edit_first(&mut app, &pipeline, 0.02);
    let mut old_frames = 0;
    for _ in 0..200 {
        update(&mut app);
        let world = app.world();
        // There is nothing to read while the mesh is being voxelized again to hold what the step
        // reads.
        let readable = try_read_back_at(world, sphere, FieldAt::Result).is_some();
        if readable && is_offset(world, sphere, 0.0) {
            old_frames += 1;
        } else if readable {
            assert!(is_offset(world, sphere, 0.02), "half a run is shown");
        }
        if settled(world, sphere) {
            break;
        }
    }
    assert!(settled(app.world(), sphere));
    assert!(is_offset(app.world(), sphere, 0.02));
    assert!(old_frames > 1, "the run was not spread over frames");
}

/// A dragged value changes in every frame, which is faster than a long pipeline can run. Each
/// run is still finished, and not dropped for the next one, so that the preview follows.
#[tag(slow)]
#[test]
fn a_value_dragged_shows_as_it_goes() {
    let mut app = headless_app();
    let (sphere, pipeline) = long_pipeline(&mut app, 6);
    let mut shown = vec![app.world().get::<SdfData>(sphere).unwrap().sdf.id()];
    for frame in 1..=60 {
        edit_first(&mut app, &pipeline, f64::from(frame) * 1e-4);
        update(&mut app);
        let now = app.world().get::<SdfData>(sphere).unwrap().sdf.id();
        if shown.last() != Some(&now) {
            shown.push(now);
        }
    }
    assert!(
        shown.len() > 3,
        "{} results shown in 60 frames",
        shown.len()
    );
    update_until(&mut app, "the drag to settle", |world| {
        settled(world, sphere)
    });
    assert!(is_offset(app.world(), sphere, 0.006));
}

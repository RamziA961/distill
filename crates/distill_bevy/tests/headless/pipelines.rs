//! Pipelines of several steps: chaining, rerunning from the step that changed, steps that
//! pass their input through, the preview, and loading from a file.

use bevy::{
    prelude::*,
    render::{
        RenderApp,
        renderer::{RenderDevice, RenderQueue},
    },
};
use distill_bevy::{
    BRICK_BYTES, BrickBudget, Coarsened, FieldAt, Pipeline, PipelineStatus, PipelineStep,
    ScriptSource, SdfData, SdfPipeline, SparseFields, StepError, VoxelResolution,
};
use distill_gpu::ScriptError;

use super::{
    OFFSET, add_pipeline, add_script, assert_offset, edit_pipeline, headless_app, is_computed,
    is_offset, offset_by, piped_sphere, read_back, read_back_at, spawn_sphere, try_read_back_at,
    update, update_until,
};

/// Slabs across x, an eighth of a unit apart: surface in every cell of a grid about the
/// unit sphere.
const SLABS: &str =
    "fn sdf(p: vec3<f32>, d: f32) -> f32 { return abs(fract(p.x * 8.0) - 0.5) / 8.0 - 0.01; }";

/// A sphere running two offset steps, by `first` then by `second`.
fn two_offsets(app: &mut App, first: f64, second: f64) -> (Entity, Handle<Pipeline>) {
    let script = add_script(app, OFFSET);
    let pipeline = add_pipeline(
        app,
        vec![
            PipelineStep::new(script.clone()).with_values([("amount", first)]),
            PipelineStep::new(script).with_values([("amount", second)]),
        ],
    );
    let piped = piped_sphere(app, SdfPipeline::new(pipeline.clone()));
    (piped, pipeline)
}

fn status(world: &World, entity: Entity) -> &PipelineStatus {
    world.get::<PipelineStatus>(entity).unwrap()
}

#[test]
fn each_step_reads_what_the_one_before_wrote() {
    let mut app = headless_app();
    let (piped, _) = two_offsets(&mut app, 0.25, 0.5);
    assert_offset(app.world(), piped, 0.75);
}

/// The same script runs in both steps; each keeps its own values.
#[test]
fn changing_a_step_reruns_the_pipeline() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);

    // Values that reach about as far, so the grid keeps its room and is not voxelized
    // again.
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[1].script_mut().unwrap().values = vec![("amount".into(), 0.4)];
    });
    update_until(&mut app, "the second step's change to run", |world| {
        is_offset(world, piped, 0.65)
    });
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].script_mut().unwrap().values = vec![("amount".into(), 0.15)];
    });
    update_until(&mut app, "the first step's change to run", |world| {
        is_offset(world, piped, 0.55)
    });
}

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

/// A step that cannot run is reported, passes its input through, and the steps after it
/// still run.
#[test]
fn steps_after_one_that_cannot_run_still_run() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].script_mut().unwrap().values = vec![("amout".into(), 0.1)];
    });
    update_until(&mut app, "the first step to pass its input", |world| {
        is_offset(world, piped, 0.5)
    });
    let status = status(app.world(), piped);
    assert!(status.step_error(0).is_some());
    assert!(status.step_error(1).is_none());
}

/// Steps that pass their input through need no run when one takes another's place, but
/// each must still say why it does.
#[test]
fn a_steps_error_follows_it_when_nothing_runs_again() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[0].script_mut().unwrap().values = vec![("amout".into(), 0.1)];
        p.steps[1].enabled = false;
    });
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

/// A step the GPU refuses, here for an array of no elements, passes its input
/// through and says why, and runs once its value is one the GPU takes.
#[test]
fn a_step_the_gpu_refuses_passes_its_input_through() {
    let mut app = headless_app();
    let sized = add_script(
        &mut app,
        "override size: u32;
         var<workgroup> scratch: array<f32, size>;
         fn sdf(p: vec3<f32>, d: f32) -> f32 { return d - 0.1 + 0.0 * scratch[0]; }",
    );
    let offset = add_script(&mut app, OFFSET);
    let step = |size: f64| PipelineStep::new(sized.clone()).with_values([("size", size)]);
    let pipeline = add_pipeline(
        &mut app,
        vec![
            step(0.0),
            PipelineStep::new(offset).with_values([("amount", 0.15)]),
        ],
    );
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    let settle = |app: &mut App| {
        update_until(app, "the pipeline to settle", |world| {
            is_settled(world, piped)
        });
    };
    settle(&mut app);
    let refused = status(app.world(), piped).step_error(0);
    assert!(
        matches!(refused, Some(StepError::Script(ScriptError::Pipeline(_)))),
        "{refused:?}"
    );
    assert_offset(app.world(), piped, 0.15);

    edit_pipeline(&mut app, &pipeline, |p| p.steps[0] = step(4.0));
    settle(&mut app);
    assert!(status(app.world(), piped).step_error(0).is_none());
    assert_offset(app.world(), piped, 0.25);
}

#[test]
fn adding_and_removing_steps_reruns_the_pipeline() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    let script = add_script(&mut app, OFFSET);

    // A step that shrinks, so the grid keeps its room and is not voxelized again, which
    // would rerun every step.
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps
            .push(PipelineStep::new(script).with_values([("amount", -0.125)]));
    });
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

/// The preview can show any step's output; export keeps reading the last step's.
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

    app.world_mut()
        .get_mut::<SdfPipeline>(piped)
        .unwrap()
        .preview = Some(0);
    update_until(&mut app, "the preview to change", |world| {
        let (result, preview) = sdf(world);
        preview != result
    });
    assert_offset(app.world(), piped, 0.75);

    app.world_mut()
        .get_mut::<SdfPipeline>(piped)
        .unwrap()
        .preview = None;
    update_until(&mut app, "the preview to return", |world| {
        let (result, preview) = sdf(world);
        preview == result
    });
    assert_offset(app.world(), piped, 0.75);
}

/// Each step's result, and the voxelized mesh, can be read back as well as the pipeline's.
#[test]
fn each_steps_field_reads_back() {
    let mut app = headless_app();
    let (piped, _) = two_offsets(&mut app, 0.25, 0.5);
    assert_offset(app.world(), piped, 0.75);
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
            .map(|read| {
                let read = read.unwrap();
                let field = distill_core::Field::sparse(&read);
                field
                    .grid
                    .indices()
                    .map(|index| field.at(index))
                    .collect::<Vec<_>>()
            })
    };
    assert_eq!(world.get::<SdfData>(piped).unwrap().steps(), 2);
    let grid = world.get::<SdfData>(piped).unwrap().grid;
    let plain = read(FieldAt::Source).unwrap();
    for (at, amount) in [
        (FieldAt::Source, 0.0),
        (FieldAt::Step(0), 0.25),
        (FieldAt::Step(1), 0.75),
        (FieldAt::Result, 0.75),
    ] {
        let values = read(at).unwrap();
        for (p, s) in plain.iter().zip(&values) {
            assert!(
                offset_by(&grid, *p, amount, *s),
                "{at:?}: {s}, expected {p} - {amount}"
            );
        }
    }
    assert!(read(FieldAt::Step(2)).is_none());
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

/// The example pipeline loads from its file, with its scripts.
#[test]
fn an_example_pipeline_loads_from_its_file() {
    let mut app = headless_app();
    let pipeline = app
        .world()
        .resource::<AssetServer>()
        .load("pipelines/grow_and_ripple.pipeline.ron");
    let piped = spawn_sphere(&mut app, Vec3::ZERO, 1.0);
    app.world_mut()
        .entity_mut(piped)
        .insert(SdfPipeline::new(pipeline));
    update_until(&mut app, "the pipeline to run", |world| {
        is_computed(world, piped) && status(world, piped).is_settled()
    });
    let status = status(app.world(), piped);
    assert!(status.error().is_none());
    assert!((0..2).all(|step| status.step_error(step).is_none()));
    // Grown and rippled, so no longer the plain sphere.
    let plain = read_back_at(app.world(), piped, FieldAt::Source);
    let piped = read_back(app.world(), piped);
    assert!(plain.iter().zip(&piped).any(|(p, s)| (p - s).abs() > 0.01));
}

fn is_settled(world: &mut World, entity: Entity) -> bool {
    status(world, entity).is_settled()
}

/// A changed value unsettles the pipeline until its rerun is done; settled, the SDF is the
/// new one.
#[test]
fn the_pipeline_settles_once_a_change_has_run() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    update_until(&mut app, "the pipeline to settle", |world| {
        is_settled(world, piped)
    });

    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[1].script_mut().unwrap().values = vec![("amount".into(), 0.1)];
    });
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

/// An edited script runs its last version until the edit compiles, so the pipeline is not
/// settled until the edit has compiled and run.
#[test]
fn an_edited_script_unsettles_the_pipeline_until_it_has_compiled_and_run() {
    let mut app = headless_app();
    let (piped, pipeline) = two_offsets(&mut app, 0.25, 0.5);
    update_until(&mut app, "the pipeline to settle", |world| {
        is_settled(world, piped)
    });

    let script = app
        .world()
        .resource::<Assets<Pipeline>>()
        .get(&pipeline)
        .unwrap()
        .steps[0]
        .script()
        .unwrap()
        .source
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
    assert_offset(app.world(), piped, 1.5);
}

/// How many fields the render world holds: the voxelized mesh and the steps' outputs.
fn fields(app: &mut App) -> usize {
    app.sub_app(RenderApp)
        .world()
        .resource::<SparseFields>()
        .len()
}

/// A long pipeline keeps its result, not an output a step, and computes the others again
/// when they are read.
#[test]
fn a_long_pipeline_keeps_few_fields() {
    let mut app = headless_app();
    let script = add_script(&mut app, OFFSET);
    let steps = (0..8)
        .map(|_| PipelineStep::new(script.clone()).with_values([("amount", 0.0625)]))
        .collect();
    let pipeline = add_pipeline(&mut app, steps);
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline));
    update_until(&mut app, "the pipeline to settle", |world| {
        status(world, piped).is_settled()
    });
    assert_offset(app.world(), piped, 0.5);
    // The voxelized mesh and the result: the fields steps between took turns with are let
    // go of once settled, a frame later.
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

/// A value dragged on a step, changed every frame, so each run is asked for before the
/// last is heard of, ends with the last value's result.
fn drag_a_value(app: &mut App) {
    let script = add_script(app, OFFSET);
    let steps = (0..3)
        .map(|_| PipelineStep::new(script.clone()).with_values([("amount", 0.125)]))
        .collect();
    let pipeline = add_pipeline(app, steps);
    let piped = piped_sphere(app, SdfPipeline::new(pipeline.clone()));
    for frame in 0..12 {
        // Shrinking, so the grid keeps its room.
        let amount = 0.125 - 0.005 * f64::from(frame);
        edit_pipeline(app, &pipeline, |p| {
            p.steps[2].script_mut().unwrap().values = vec![("amount".into(), amount)];
        });
        update(app);
    }
    update_until(app, "the dragged value to settle", |world| {
        status(world, piped).is_settled()
    });
    assert_offset(app.world(), piped, 0.25 + 0.125 - 0.055);
}

#[test]
fn a_value_dragged_every_frame_ends_with_its_last_result() {
    drag_a_value(&mut headless_app());
}

/// As the window has it: the render world runs a frame behind the main world, so a run is
/// heard of a frame later still.
#[test]
fn a_value_dragged_with_pipelined_rendering_ends_with_its_last_result() {
    drag_a_value(&mut super::pipelined_headless_app());
}

/// Previewing a step whose output needs no field of its own, the last step's, which is the
/// result, or one before any step that runs, which is the voxelized mesh, shows it at once,
/// without waiting for a run.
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

    // Step 0 switched off: previewing it shows the voxelized mesh, neither the result nor
    // the field step 0 had.
    edit_pipeline(&mut app, &pipeline, |p| p.steps[0].enabled = false);
    update_until(&mut app, "the first step to be skipped", |world| {
        is_offset(world, piped, 0.5)
    });
    let (shown, result) = preview(&mut app, Some(0));
    assert!(shown != result && shown != step_0);
}

/// A step that puts surface in every cell takes far more bricks than the sphere it reads,
/// more than its first pools hold: it runs again with room for them, and its result holds
/// what it computes at every voxel near the surface.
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
    let band = distill_core::sparse::BAND_VOXELS * grid.voxel_size;
    let n = grid.resolution;
    for z in 0..n.z {
        for y in 0..n.y {
            for x in 0..n.x {
                let voxel = UVec3::new(x, y, z);
                let p = grid.voxel_center(voxel);
                // WGSL's fract is x - floor(x), Rust's keeps the sign.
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

/// The resolution follows the bricks the steps need: a step needing more than the budget
/// has the mesh voxelized coarser, and switching it off voxelizes it again at the
/// resolution set, where the mesh alone fits.
#[test]
fn the_resolution_follows_the_bricks_the_steps_need() {
    let mut app = headless_app();
    // More than the sphere's surface takes at the tests' resolution, fewer than slabs
    // through every cell of the box about it, clear of the grid's faces, do.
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
    // The mesh alone, at the resolution set.
    edit_pipeline(&mut app, &pipeline, |p| p.steps[0].enabled = false);
    update_until(&mut app, "the mesh to be voxelized", |world| {
        is_computed(world, piped) && status(world, piped).is_settled()
    });
    let fine = voxel_size(app.world());
    // As often as the steps ask for it, not only the first time.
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

/// A mesh whose room alone makes its voxels coarser is coarsened for its bricks from there,
/// not by its room a second time, and gets back what its room allows once they fit.
#[test]
fn room_and_bricks_do_not_coarsen_a_mesh_twice_over() {
    let mut app = headless_app();
    app.insert_resource(BrickBudget(1000 * BRICK_BYTES));
    // Balls far out on every side, for the room, and slabs in the box about the mesh, for
    // the bricks.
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
        edit_pipeline(&mut app, &pipeline, |p| {
            p.steps[0].script_mut().unwrap().values = vec![("slabs".into(), slabs)];
        });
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
    // As its bricks need, going as the square of the resolution, and little more.
    let needed = (coarsened.bricks as f32 / coarsened.most as f32).sqrt();
    assert!(
        cut > roomy && cut < roomy * needed * 1.3,
        "{cut} from {roomy}, for {coarsened:?}"
    );
    assert_eq!(settled(0.0), (roomy, None));
}

/// A tunnel through a sphere, too thin for any cell's corners to see, leaks past its
/// bricks further than the rounds that give it more can follow: each gives bricks a cell
/// further in from each end. The status says so of its step, by its index in the pipeline,
/// and not of the step switched off before it, which runs nothing and is counted by
/// nothing.
#[test]
fn a_step_that_leaks_past_its_bricks_says_so() {
    let mut app = headless_app();
    // Fine enough that the sphere is many more cells across than the rounds reach.
    app.insert_resource(VoxelResolution(256));
    let off = add_script(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d; }",
    );
    let tunnel = add_script(
        &mut app,
        "override x: f32; override z: f32; override width: f32;
         fn sdf(p: vec3<f32>, d: f32) -> f32 {
             return select(d, -d, length(p.xz - vec2<f32>(x, z)) < width);
         }",
    );
    let mut off = PipelineStep::new(off);
    off.enabled = false;
    let pipeline = add_pipeline(
        &mut app,
        vec![
            off,
            PipelineStep::new(tunnel).with_values([("x", 0.0), ("z", 0.0), ("width", 0.0)]),
        ],
    );
    let piped = piped_sphere(&mut app, SdfPipeline::new(pipeline.clone()));
    // On the middle voxel of a cell across, so no corner is in the tunnel.
    let grid = app.world().get::<SdfData>(piped).unwrap().grid;
    let first = grid.voxel_center(UVec3::ZERO);
    let middle = (-first / grid.voxel_size).round().as_uvec3() / 8 * 8 + 4;
    let axis = grid.voxel_center(middle);
    edit_pipeline(&mut app, &pipeline, |p| {
        p.steps[1].script_mut().unwrap().values = vec![
            ("x".into(), f64::from(axis.x)),
            ("z".into(), f64::from(axis.z)),
            ("width".into(), f64::from(1.5 * grid.voxel_size)),
        ];
    });
    update_until(&mut app, "the tunnel's run to be counted", |world| {
        status(world, piped).is_settled() && status(world, piped).leaked(1)
    });
    assert!(!status(app.world(), piped).leaked(0));

    edit_pipeline(&mut app, &pipeline, |p| p.steps[1].enabled = false);
    update_until(&mut app, "the tunnel to be switched off", |world| {
        status(world, piped).is_settled() && !status(world, piped).leaked(1)
    });
}

/// A mesh voxelized again keeps the old grid's preview on show until the new grid's is
/// there, and then lets go of it.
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
    // What is dropped is freed a frame or two later.
    for _ in 0..5 {
        update(&mut app);
    }
    let device = app.world().resource::<RenderDevice>().wgpu_device();
    // Not every backend reports what it has allocated.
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

/// A sphere under `steps` offsets that add nothing, but for the first, whose amount is
/// `edit_first`'s to change.
fn long_pipeline(app: &mut App, steps: usize) -> (Entity, Handle<Pipeline>) {
    let steps = (0..steps)
        .map(|_| PipelineStep::new(add_script(app, OFFSET)).with_values([("amount", 0.0)]))
        .collect();
    let pipeline = add_pipeline(app, steps);
    let sphere = piped_sphere(app, SdfPipeline::new(pipeline.clone()));
    (sphere, pipeline)
}

fn edit_first(app: &mut App, pipeline: &Handle<Pipeline>, amount: f64) {
    edit_pipeline(app, pipeline, |p| {
        p.steps[0].script_mut().unwrap().values = vec![("amount".into(), amount)];
    });
}

fn settled(world: &World, entity: Entity) -> bool {
    world
        .get::<PipelineStatus>(entity)
        .is_some_and(PipelineStatus::is_settled)
}

/// Steps write the same few fields in turn, in runs and in rough looks, so a longer pipeline
/// needs no more GPU memory, even while it runs.
#[test]
fn a_longer_pipeline_takes_no_more_memory_at_its_peak() {
    let peak = |steps| {
        let mut app = headless_app();
        let (sphere, pipeline) = long_pipeline(&mut app, steps);
        let mut peak = 0;
        for amount in [0.01, 0.02] {
            edit_first(&mut app, &pipeline, amount);
            // The change is seen in the first frame.
            app.update();
            for frame in 0.. {
                let device = app.world().resource::<RenderDevice>().wgpu_device();
                let report = device.generate_allocator_report()?;
                peak = peak.max(report.total_allocated_bytes);
                if settled(app.world(), sphere) {
                    break;
                }
                assert!(frame < 2000, "the steps never settle");
                // Not waiting for the GPU, which would free what is dropped at once.
                app.update();
            }
        }
        Some(peak)
    };
    // Not every backend reports what it has allocated.
    let (Some(short), Some(long)) = (peak(3), peak(12)) else {
        return;
    };
    assert!(
        long < short + short / 10,
        "3 steps took {short} bytes at their peak, 12 took {long}"
    );
}

/// A run spread over frames never writes a field that is shown: read at any frame, the
/// result is the last run's or the new one's, whole.
#[test]
fn a_result_being_replaced_stays_whole() {
    let mut app = headless_app();
    let (sphere, pipeline) = long_pipeline(&mut app, 6);
    // Within the band the mesh holds, so the first run is exact.
    edit_first(&mut app, &pipeline, 0.02);
    let mut old_frames = 0;
    for _ in 0..200 {
        update(&mut app);
        let world = app.world();
        // Nothing to read while the mesh is voxelized again, to hold what the step reads.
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

/// A value dragged changes every frame, faster than a long pipeline's runs: each run is
/// finished rather than dropped for the next, so the preview follows.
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

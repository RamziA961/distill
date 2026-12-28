//! Tests what is said about a model while it is not up to date yet.

use std::sync::mpsc::{Sender, channel};

use bevy::{ecs::system::RunSystemOnce, prelude::*, tasks::AsyncComputeTaskPool};
use distill_bevy::{CurrentWork, FieldSource, Pipeline, SdfPipeline, VoxelizeTargetMarker, Work};
use distill_core::WorkBox;

use super::{
    OFFSET, add_pipeline, edit_pipeline, headless_app, set_values, spawn_sphere, step_with,
    update_until,
};

/// Keeps shaders from compiling in the background until this is dropped. Those that had started
/// before still finish.
struct NoCompiling {
    _threads: Vec<Sender<()>>,
}

impl NoCompiling {
    fn new() -> Self {
        let pool = AsyncComputeTaskPool::get();
        let block = |_| {
            let (threads, dropped) = channel();
            pool.spawn(async move { _ = dropped.recv() }).detach();
            threads
        };
        Self {
            _threads: (0..pool.thread_num()).map(block).collect(),
        }
    }
}

/// Every kind of work that is said to go on for `model` until it has settled, in order. The app
/// draws after each frame, so this is what a user can see.
fn work_until_settled(app: &mut App, model: Entity) -> Vec<Work> {
    let mut seen = Vec::new();
    // A small shader could be ready before this has looked at the frame that asked for it.
    let mut held = NoCompiling::new();
    update_until(app, "the model to settle", |world| {
        let work = world
            .run_system_once(move |work: CurrentWork| work.of(model))
            .unwrap();
        if let Some(work) = &work
            && seen.last() != Some(work)
        {
            seen.push(work.clone());
        }
        drop(std::mem::replace(&mut held, NoCompiling::new()));
        work.is_none()
    });
    seen
}

fn compiling(steps: &[usize]) -> Work {
    let steps = steps.to_vec();
    Work::Compiling { steps }
}

fn offsets(app: &mut App) -> (Entity, Handle<Pipeline>) {
    let steps = [0.1, 0.2].map(|amount| step_with(app, OFFSET, &[("amount", amount)]));
    let pipeline = add_pipeline(app, steps.into());
    let model = spawn_sphere(app, Vec3::ZERO, 1.0);
    let piped = SdfPipeline::new(pipeline.clone());
    app.world_mut().entity_mut(model).insert(piped);
    (model, pipeline)
}

/// Each kind of work can be seen when a model opens. This also shows that frames are drawn while
/// shaders compile: otherwise, compiling would be over in the first frame that could say so.
#[test]
fn opening_a_model_says_what_is_being_done() {
    let mut app = headless_app();
    let (model, _) = offsets(&mut app);
    let seen = work_until_settled(&mut app, model);
    for work in [
        compiling(&[]),
        compiling(&[0, 1]),
        Work::FittingGrid,
        Work::Voxelizing,
        Work::Checking,
    ] {
        assert!(seen.contains(&work), "{work:?} is missing: {seen:?}");
    }
}

/// Nothing is said about a mesh if the object has none.
#[test]
fn an_object_without_a_mesh_has_none_to_voxelize() {
    let mut app = headless_app();
    let step = step_with(&mut app, OFFSET, &[]);
    let pipeline = add_pipeline(&mut app, vec![step]);
    let blank = FieldSource::Blank(WorkBox::default());
    let parts = (blank, VoxelizeTargetMarker, SdfPipeline::new(pipeline));
    let model = app.world_mut().spawn(parts).id();
    let seen = work_until_settled(&mut app, model);
    assert!(seen.contains(&Work::FittingGrid), "{seen:?}");
    assert!(
        !seen.contains(&Work::Voxelizing) && !seen.contains(&Work::PreparingMesh),
        "{seen:?}"
    );
}

/// Only what has to be compiled is said to be. A new value needs no new shaders. If a step before
/// it is switched off, a new step still has its own number.
#[test]
fn only_new_steps_are_said_to_compile() {
    let mut app = headless_app();
    let (model, pipeline) = offsets(&mut app);
    work_until_settled(&mut app, model);
    let compiled = |seen: Vec<Work>| -> Vec<Work> {
        let compiles = |work: &Work| matches!(work, Work::Compiling { .. });
        seen.into_iter().filter(compiles).collect()
    };

    set_values(&mut app, &pipeline, 0, &[("amount", 0.15)]);
    let seen = work_until_settled(&mut app, model);
    assert!(!seen.is_empty(), "the change was noticed");
    assert_eq!(compiled(seen), []);

    let added = step_with(
        &mut app,
        "fn sdf(p: vec3<f32>, d: f32) -> f32 { return d + 0.05; }",
        &[],
    );
    edit_pipeline(&mut app, &pipeline, |pipeline| {
        pipeline.steps[0].enabled = false;
        pipeline.steps.push(added);
    });
    let seen = compiled(work_until_settled(&mut app, model));
    assert!(
        !seen.is_empty() && seen.iter().all(|work| *work == compiling(&[2])),
        "{seen:?}"
    );
}

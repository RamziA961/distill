//! Tests of the queue, with methods that stand in for the real ones.

use bevy::window::WindowFocused;
use distill_bevy::{SdfPipeline, VoxelResolution};
use distill_settings::{Change, SettingsPlace};

use super::*;
use crate::settings::SettingsPlugin;

/// What was called, in order.
#[derive(Resource, Default)]
struct Called(Vec<Value>);

/// The command that is not ready, if any is.
#[derive(Resource, Default)]
struct NotReady(Option<&'static str>);

/// An app with the queue, in which `distill/command` notes its parameters.
fn app() -> App {
    let mut app = App::new();
    app.init_resource::<Called>()
        .init_resource::<NotReady>()
        .init_resource::<AgentExports>();
    let command =
        |In(request): In<Option<Value>>, not_ready: Res<NotReady>, mut called: ResMut<Called>| {
            let request = request.unwrap();
            if not_ready
                .0
                .is_some_and(|name| request["params"]["command"] == name)
            {
                return Err(BrpError {
                    code: NOT_READY,
                    message: "Busy.".into(),
                    data: None,
                });
            }
            called.0.push(request["params"].clone());
            answer(request["folder"].clone())
        };
    let world = app.world_mut();
    let command = world.register_system(command);
    let status = world.register_system(|In(_): In<Option<Value>>| answer(Status::default()));
    let render = world.register_system(|In(request): In<Option<Value>>, mut commands: Commands| {
        let path = request.unwrap()["params"]["path"].clone();
        commands.spawn(Picture(path.as_str().unwrap().into()));
        answer(json!({ "path": path }))
    });
    let mut methods = RemoteMethods::new();
    for (name, system) in [
        (method::COMMAND, command),
        (method::STATUS, status),
        (method::RENDER, render),
    ] {
        methods.insert(name, RemoteMethodSystemId::Instant(system));
    }
    app.insert_resource(methods)
        .init_resource::<Queue>()
        .add_systems(Update, advance);
    app
}

fn call_start(app: &mut App, method: &str, params: Value, steps: WaitForSteps) -> BrpResult<Work> {
    let request = json!({
        "method": method::START,
        "params": { "method": method, "params": params, "steps": steps },
        "folder": "/home",
    });
    let started = app.world_mut().run_system_cached_with(start, Some(request));
    started
        .unwrap()
        .map(|work| serde_json::from_value(work).unwrap())
}

fn started(app: &mut App, method: &str, params: Value) -> Work {
    call_start(app, method, params, WaitForSteps::No).unwrap()
}

fn call_cancel(app: &mut App, work: usize) {
    let request = json!({ "method": method::CANCEL, "params": { "work": work } });
    let cancelled = app
        .world_mut()
        .run_system_cached_with(cancel, Some(request));
    cancelled.unwrap().unwrap();
}

fn asked(app: &mut App, work: usize) -> BrpResult<Progress> {
    let request = json!({ "method": method::WORK, "params": { "work": work } });
    let asked = app
        .world_mut()
        .run_system_cached_with(progress, Some(request));
    asked
        .unwrap()
        .map(|progress| serde_json::from_value(progress).unwrap())
}

#[test]
fn methods_are_called_in_turn_one_in_each_frame() {
    let mut app = app();
    for number in 0..3 {
        let work = started(&mut app, method::COMMAND, json!(number));
        assert_eq!(work, Work { work: number });
    }
    for done in 1..=3 {
        app.update();
        assert_eq!(app.world().resource::<Called>().0.len(), done);
    }
    assert_eq!(
        app.world().resource::<Called>().0,
        [json!(0), json!(1), json!(2)]
    );
    // The answer can be asked for again. It shows that the client's folder was passed on.
    for _ in 0..2 {
        let Progress::Done(finished) = asked(&mut app, 0).unwrap() else {
            panic!("it is done");
        };
        assert_eq!(finished.answer, json!("/home"));
    }
    assert_eq!(
        asked(&mut app, 3).unwrap_err().code,
        distill_protocol::REFUSED
    );
}

#[test]
fn what_is_not_ready_is_tried_again_and_holds_up_the_rest() {
    let mut app = app();
    app.insert_resource(NotReady(Some("set_size")));
    let command = json!({ "command": "set_size" });
    started(&mut app, method::COMMAND, command);
    started(&mut app, method::STATUS, json!({}));
    for _ in 0..3 {
        app.update();
    }
    let waiting = |why: &str| Ok(Progress::Waiting(why.into()));
    assert_eq!(asked(&mut app, 0), waiting("Busy."));
    assert_eq!(asked(&mut app, 1), waiting("Waiting for earlier work"));

    app.insert_resource(NotReady(None));
    app.update();
    app.update();
    for work in [0, 1] {
        assert!(matches!(asked(&mut app, work), Ok(Progress::Done(_))));
    }
}

/// Whether each of `works` is done.
fn done<const N: usize>(app: &mut App, works: [usize; N]) -> [bool; N] {
    works.map(|work| matches!(asked(app, work), Ok(Progress::Done(_))))
}

/// An export does not change the object, so its answer stays right.
#[test]
fn what_only_looks_at_the_model_passes_an_export_that_is_not_ready() {
    let mut app = app();
    app.insert_resource(NotReady(Some("export_mesh")));
    started(
        &mut app,
        method::COMMAND,
        json!({ "command": "export_mesh" }),
    );
    started(&mut app, method::STATUS, json!({}));
    started(&mut app, method::COMMAND, json!({ "command": "undo" }));
    started(&mut app, method::STATUS, json!({}));
    for _ in 0..4 {
        app.update();
    }
    assert_eq!(done(&mut app, [0, 1, 2, 3]), [false, true, false, false]);
    app.insert_resource(NotReady(None));
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(done(&mut app, [0, 1, 2, 3]), [true; 4]);
}

/// A picture is drawn a few frames after it was asked for, and has to show the model of that time.
#[test]
fn nothing_else_is_called_until_a_picture_is_written() {
    let mut app = app();
    let path = std::env::temp_dir().join(format!("distill-work-{}.png", std::process::id()));
    // One that was there before says nothing about the new one.
    std::fs::write(&path, "an old picture").unwrap();
    started(&mut app, method::RENDER, json!({ "path": path }));
    started(&mut app, method::COMMAND, json!("after"));
    started(
        &mut app,
        method::RENDER,
        json!({ "path": "/nowhere/a.png" }),
    );
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(done(&mut app, [0, 1]), [false, false]);
    let written = |app: &mut App| {
        let world = app.world_mut();
        let picture = world
            .query_filtered::<Entity, With<Picture>>()
            .single(world);
        world.despawn(picture.unwrap());
        app.update();
        app.update();
    };
    written(&mut app);
    assert_eq!(done(&mut app, [0, 1]), [true, true]);
    std::fs::remove_file(path).unwrap();

    app.update();
    written(&mut app);
    let error = asked(&mut app, 2).unwrap_err();
    assert!(error.message.contains("/nowhere/a.png"), "{error:?}");
}

#[test]
fn work_waits_for_the_steps_before_or_after_it() {
    let mut app = app();
    // A model without a status has not run its steps yet.
    let model = app
        .world_mut()
        .spawn(SdfPipeline::new(Handle::default()))
        .id();
    for steps in [WaitForSteps::No, WaitForSteps::After, WaitForSteps::Before] {
        call_start(&mut app, method::COMMAND, json!(steps), steps).unwrap();
    }
    for _ in 0..4 {
        app.update();
    }
    assert_eq!(done(&mut app, [0, 1, 2]), [true, false, false]);
    let called = |app: &App| app.world().resource::<Called>().0.len();
    assert_eq!(called(&app), 2);
    // Without an object, there are no steps to wait for.
    app.world_mut().despawn(model);
    app.update();
    assert_eq!(done(&mut app, [0, 1, 2]), [true; 3]);
    assert_eq!(called(&app), 3);
}

/// Settings in which agents are turned off.
struct Off;

impl SettingsPlace for Off {
    fn text(&self) -> std::io::Result<Option<Vec<u8>>> {
        Ok(Some(br#"{ "agents": { "enabled": false } }"#.into()))
    }

    fn replace(&self, _: &Change) -> std::io::Result<Vec<u8>> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

#[test]
fn what_waits_is_refused_once_agents_are_turned_off() {
    let mut app = app();
    started(&mut app, method::COMMAND, json!("waiting"));
    // These are only for the detail of the grid, which is a setting too.
    app.init_resource::<VoxelResolution>()
        .add_message::<WindowFocused>()
        .add_plugins(SettingsPlugin {
            place: std::sync::Arc::new(Off),
        });
    app.update();
    assert_eq!(asked(&mut app, 0).unwrap_err().message, AGENTS_OFF);
    assert!(app.world().resource::<Called>().0.is_empty());
}

/// The work before and after it is still done.
#[test]
fn what_has_not_begun_can_be_cancelled() {
    let mut app = app();
    for number in 0..3 {
        started(&mut app, method::COMMAND, json!(number));
    }
    app.update();
    for work in [0, 1, 7] {
        call_cancel(&mut app, work);
    }
    app.update();
    app.update();
    assert_eq!(app.world().resource::<Called>().0, [json!(0), json!(2)]);
    assert_eq!(done(&mut app, [0, 2]), [true, true], "the first was done");
    assert_eq!(
        asked(&mut app, 1).unwrap_err().code,
        distill_protocol::CANCELLED
    );
}

#[test]
fn old_results_are_forgotten() {
    let mut app = app();
    for number in 0..=RESULTS_KEPT {
        started(&mut app, method::COMMAND, json!(number));
        app.update();
    }
    assert!(asked(&mut app, 0).is_err());
    assert!(asked(&mut app, 1).is_ok());
}

/// Bevy's own methods can change anything in the app, and starting something twice has no use.
#[test]
fn only_distills_other_methods_can_be_started() {
    let mut app = app();
    for method in ["world.query", method::START, method::WORK, method::CANCEL] {
        assert!(
            call_start(&mut app, method, json!({}), WaitForSteps::No).is_err(),
            "{method}"
        );
    }
    started(&mut app, "distill/nothing", json!({}));
    app.update();
    let error = asked(&mut app, 0).unwrap_err();
    assert!(error.message.contains("distill/nothing"), "{error:?}");
}

//! Work that agents start in the window.

use bevy_remote::{BrpMessage, BrpResult, BrpSender};
use distill_local::settings::SettingsFile;
use distill_protocol::{
    CANCELLED, Finished, Progress, Request, StartParams, Subject, WaitForSteps, Work, method,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;

use super::*;
use crate::{remote::DistillRemotePlugin, settings::SettingsPlugin};

/// Asks for `method` as a client does. The answer arrives in the next frame.
fn ask(app: &TestApp, method: &str, params: impl Serialize) -> async_channel::Receiver<BrpResult> {
    let request = Request {
        method: method.into(),
        params: Some(json!(params)),
        folder: None,
    };
    let (sender, answer) = async_channel::bounded(1);
    let message = BrpMessage {
        method: method.into(),
        params: Some(json!(request)),
        sender,
    };
    let requests = app.app.world().resource::<BrpSender>();
    requests.try_send(message).unwrap();
    answer
}

fn answered<T: DeserializeOwned>(answer: &async_channel::Receiver<BrpResult>) -> T {
    serde_json::from_value(answer.try_recv().unwrap().unwrap()).unwrap()
}

/// Starts `method`, whose number is there after the next frame.
fn start(
    app: &TestApp,
    method: &str,
    params: serde_json::Value,
    steps: WaitForSteps,
) -> async_channel::Receiver<BrpResult> {
    let params = StartParams {
        method: method.into(),
        params: Some(params),
        steps,
    };
    ask(app, method::START, params)
}

fn finish(app: &mut TestApp, work: Work) -> Finished {
    let started = Instant::now();
    loop {
        let answer = ask(app, method::WORK, work);
        app.frame();
        match answered(&answer) {
            Progress::Done(finished) => return *finished,
            Progress::Waiting(why) => {
                assert!(started.elapsed() < Duration::from_secs(180), "{why}");
            }
        }
    }
}

/// The app with its control server, which no other program can reach.
fn with_agents(first: Option<First>) -> TestApp {
    TestApp::start(build_with_agents(first))
}

fn build_with_agents(first: Option<First>) -> App {
    let mut app = TestApp::build(first, crate::gpu::render_plugin());
    app.add_plugins(DistillRemotePlugin {
        windows: None,
        settings: None,
    });
    app
}

/// Adds a step that makes balls around these points.
fn balls(at: &[&str]) -> Command {
    let balls = at
        .iter()
        .map(|at| format!("length(p - vec3<f32>({at})) - 0.3"));
    let nearest = balls.reduce(|a, b| format!("min({a}, {b})")).unwrap();
    Command::AddStep {
        name: None,
        script: Some(format!(
            "fn sdf(p: vec3<f32>, d: f32) -> f32 {{ return {nearest}; }}"
        )),
        built_in: None,
        ready_made: None,
    }
}

/// Everything is started at once, before any step has run. Each file still has the model with
/// just the changes that were started before it.
#[tag(export)]
#[test]
fn a_later_change_does_not_overtake_an_export() {
    let dir = folder("agents-order");
    let first = Some(First::Blank { size: 2.0 });
    let mut app = with_agents(first);
    let export = |name: &str| Command::ExportMesh {
        dir: Some(dir.clone()),
        name: Some(name.into()),
        format: None,
        sharp_edges: false,
        overwrite: false,
    };
    let picture = json!({ "path": dir.join("picture.png"), "subject": Subject::Result });

    use WaitForSteps::{After, Before, No};
    let two_balls = balls(&["0.5, 0.0, 0.0", "-0.5, 0.0, 0.0"]);
    let started = [
        (method::COMMAND, json!(balls(&["0.5, 0.0, 0.0"])), After),
        (method::COMMAND, json!(export("one")), No),
        (method::RENDER, picture, Before),
        (method::COMMAND, json!(two_balls), After),
        (method::COMMAND, json!(export("two")), No),
    ]
    .map(|(method, params, steps)| start(&app, method, params, steps));
    app.frame();
    let [one, one_written, drawn, two, two_written] = started.map(|answer| answered(&answer));

    let app = &mut app;
    for (written, parts) in [(one_written, 1), (two_written, 2)] {
        let Finished { answer, .. } = finish(app, written);
        assert_eq!(answer["meshes"][0]["parts"], parts, "{answer}");
    }
    finish(app, drawn);
    assert!(dir.join("picture.png").exists());
    for (change, steps) in [(one, 1), (two, 2)] {
        let Finished { answer, status } = finish(app, change);
        assert_eq!(answer, json!({ "step": steps - 1 }));
        let pipeline = status.pipeline.unwrap();
        assert!(pipeline.settled);
        // The change after it may have been carried out by the time that its steps had run.
        assert!(pipeline.steps.len() >= steps);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A picture is drawn a few frames after it was asked for. The model of that time is still there,
/// even if a new object is started right after.
#[tag(export)]
#[test]
fn a_later_change_does_not_get_into_a_picture() {
    let dir = folder("agents-picture");
    let app = &mut with_agents(Some(First::Blank { size: 2.0 }));
    let render = |name: &str| json!({ "path": dir.join(name), "width": 100, "height": 100 });
    let read = |name: &str| image::open(dir.join(name)).unwrap().into_rgb8();
    use WaitForSteps::{After, Before};

    let add = start(
        app,
        method::COMMAND,
        json!(balls(&["0.5, 0.0, 0.0"])),
        After,
    );
    let alone = start(app, method::RENDER, render("alone.png"), Before);
    app.frame();
    finish(app, answered(&add));
    finish(app, answered(&alone));

    let followed = start(app, method::RENDER, render("followed.png"), Before);
    let new = Command::New {
        size: None,
        discard_unsaved: true,
    };
    let new = start(app, method::COMMAND, json!(new), After);
    app.frame();
    for work in [followed, new] {
        finish(app, answered(&work));
    }
    assert!(read("followed.png") == read("alone.png"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// With three blurs in a row, this export would take minutes. When it is cancelled, it stops within
/// seconds, leaves no file, and lets the next export begin.
#[tag(export)]
#[test]
fn an_export_that_is_under_way_can_be_cancelled() {
    if !crate::output::OFFERS_SHARP_EDGES {
        return;
    }
    let dir = folder("agents-cancelled");
    let settings = dir.join("settings.json");
    let mut app = build_with_agents(Some(First::Blank { size: 2.0 }));
    app.add_plugins(SettingsPlugin {
        place: std::sync::Arc::new(SettingsFile::at(settings.clone())),
    });
    let app = &mut TestApp::start(app);
    use WaitForSteps::{After, No};
    let blur = json!({
        "command": "add_step",
        "script": "import distill::script::blur;
            fn sdf(p: vec3<f32>, d: f32) -> f32 { return blur(p, 0.05); }",
    });
    let export = |name: &str, sharp_edges: bool| json!({ "command": "export_mesh", "dir": dir, "name": name, "sharp_edges": sharp_edges });
    start(
        app,
        method::COMMAND,
        json!(balls(&["0.0, 0.0, 0.0"])),
        After,
    );
    for _ in 0..3 {
        start(app, method::COMMAND, blur.clone(), After);
    }
    let long = start(app, method::COMMAND, export("long", true), No);
    let next = start(app, method::COMMAND, export("next", false), No);
    app.frame();
    let [long, next] = [long, next].map(|answer| answered::<Work>(&answer));
    // An empty file with this name appears as soon as distill begins to make the mesh.
    app.run_until(|_| dir.join("long.stl").exists());
    ask(app, method::CANCEL, long);
    assert_cancelled(app, long);
    assert!(!dir.join("long.stl").exists());
    finish(app, next);
    assert!(dir.join("next.stl").exists());

    // Turning off agents cancels their exports too.
    let off = start(app, method::COMMAND, export("off", true), No);
    app.frame();
    let off = answered(&off);
    app.run_until(|_| dir.join("off.stl").exists());
    std::fs::write(&settings, r#"{ "agents": { "enabled": false } }"#).unwrap();
    assert_cancelled(app, off);
    assert!(!dir.join("off.stl").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Waits for `work` to end, and checks that it was cancelled.
fn assert_cancelled(app: &mut TestApp, work: Work) {
    let started = Instant::now();
    let ended = loop {
        let answer = ask(app, method::WORK, work);
        app.frame();
        match answer.try_recv().unwrap() {
            Ok(_) => assert!(started.elapsed() < Duration::from_secs(10)),
            Err(error) => break error,
        }
    };
    assert_eq!(ended.code, CANCELLED, "{ended:?}");
}

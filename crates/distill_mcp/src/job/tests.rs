//! Tests of what the tools start in the window, and what they answer.

use std::sync::{Arc, Mutex};

use distill_protocol::{Measurement, PipelineStatus, StartParams, Status};

use super::*;
use crate::{
    local::Session,
    testing::{exporting, texts, working},
};

/// A window that is done with everything at once, and what was started in it. A step is broken, and
/// every picture that it should write is there.
fn window(test: &str) -> (Session, Arc<Mutex<Vec<StartParams>>>) {
    let started = Arc::new(Mutex::new(Vec::new()));
    let noted = started.clone();
    let session = working(test, Duration::ZERO, move |start| {
        let params = start.params.clone().unwrap();
        if let Some(path) = params["path"].as_str() {
            fs::write(path, "a picture").unwrap();
        }
        noted.lock().unwrap().push(start);
        let pipeline = PipelineStatus {
            outdated: true,
            ..Default::default()
        };
        let status = Status {
            pipeline: Some(pipeline),
            ..Default::default()
        };
        (json!({ "did": params }), status)
    });
    (session, started)
}

/// The result of the tool `name`, which is done at once.
fn result(app: &App, name: &str, arguments: Value) -> (Job, CallToolResult) {
    let job = Job::start(app, name, arguments).unwrap();
    match job
        .result(app, None, |_| ControlFlow::Continue(()))
        .unwrap()
    {
        Called::Done(result) => (job, result),
        Called::Waiting(why) => panic!("{why}"),
    }
}

/// What looks at the model has to see every change before it, and what changes the model answers
/// once the steps have run.
#[test]
fn each_tool_waits_for_the_steps_when_it_has_to() {
    let (session, started) = window("steps");
    let app = session.app(false).unwrap();
    for (name, steps) in [
        ("status", WaitForSteps::No),
        ("measure", WaitForSteps::Before),
        ("render", WaitForSteps::Before),
        ("screenshot", WaitForSteps::No),
        ("undo", WaitForSteps::After),
        ("export_mesh", WaitForSteps::No),
    ] {
        result(&app, name, json!({})).0.clean_up();
        assert_eq!(
            started.lock().unwrap().pop().unwrap().steps,
            steps,
            "{name}"
        );
    }
    result(&app, "status", json!({ "wait": true }));
    let status = started.lock().unwrap().pop().unwrap();
    assert_eq!(status.steps, WaitForSteps::Before);
    assert_eq!(status.params, Some(json!({})), "the app knows no `wait`");
}

#[test]
fn the_camera_turns_before_it_answers() {
    let (session, started) = window("camera");
    let app = session.app(false).unwrap();
    result(&app, "camera", json!({ "view": "top", "distance": 3.0 }));
    let started = started.lock().unwrap();
    let methods: Vec<_> = started.iter().map(|start| &*start.method).collect();
    assert_eq!(methods, [method::ACTION, method::CAMERA]);
    assert_eq!(started[1].params, Some(json!({ "distance": 3.0 })));
    assert!(Job::start(&app, "camera", json!({ "view": "below" })).is_err());
}

/// Turning the camera to a view is done by a separate request, which nobody waits for. It should not
/// stay on the list of unfinished work.
#[test]
fn nothing_is_left_to_cancel_once_the_camera_has_turned() {
    let (session, _) = window("turned");
    let app = session.app(false).unwrap();
    result(&app, "camera", json!({ "view": "top" }));
    assert_eq!(session.cancel_all(), 0);
}

#[test]
fn a_picture_stays_until_it_is_cleaned_up() {
    let (session, started) = window("picture");
    let app = session.app(false).unwrap();
    let (job, first) = result(&app, "render", json!({ "path": "/chosen/by/the/agent" }));
    let image = first.content[0].as_image().unwrap();
    assert_eq!(image.data, base64::encode(b"a picture"));
    let params = started.lock().unwrap().pop().unwrap().params.unwrap();
    let path = PathBuf::from(params["path"].as_str().unwrap());
    assert!(path.starts_with(folders::temporary("")), "{path:?}");
    // Another question can come before the first answer has arrived.
    let Called::Done(again) = job
        .result(&app, None, |_| ControlFlow::Continue(()))
        .unwrap()
    else {
        panic!("it is done");
    };
    assert_eq!(again, first);
    job.clean_up();
    assert!(!path.exists());
}

#[test]
fn old_pictures_are_removed_and_nothing_else_is() {
    let folder = folders::temporary(format!("distill-old-pictures-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let ours = folder.join(format!("{PICTURE}1.png"));
    let other = folder.join("holiday.png");
    for path in [&ours, &other] {
        fs::write(path, "").unwrap();
    }
    let now = SystemTime::now();
    remove_old_pictures(&folder, now);
    assert!(ours.exists(), "it is new");
    remove_old_pictures(&folder, now + 2 * PICTURES_KEPT);
    assert!(!ours.exists());
    assert!(other.exists());
    fs::remove_dir_all(folder).unwrap();
}

/// A broken step leaves the model as it was, which an agent has to know when it looks at it.
#[test]
fn what_shows_an_outdated_model_says_so() {
    let answer = |outdated, answer: Answer| {
        let pipeline = PipelineStatus {
            outdated,
            ..Default::default()
        };
        let finished = Finished {
            answer: json!(Measurement::default()),
            status: Status {
                pipeline: Some(pipeline),
                ..Default::default()
            },
        };
        answer.with(finished).unwrap()
    };
    let fine = answer(false, Answer::Measurement);
    let outdated = answer(true, Answer::Measurement);
    assert_eq!(texts(&outdated).len(), texts(&fine).len() + 1);
    assert_eq!(*texts(&outdated).last().unwrap(), OUTDATED);
    assert_eq!(
        answer(true, Answer::Data),
        answer(false, Answer::Data),
        "the status says it itself"
    );
}

#[test]
fn a_call_from_the_shell_waits_for_the_export_that_it_starts() {
    let session = exporting("shell", Duration::from_millis(200));
    let app = session.app(false).unwrap();
    let export = json!({ "command": "export_mesh" });
    let written = crate::answer(&app, method::COMMAND, export).unwrap();
    assert_eq!(written["files"], json!(["/out/cow.stl"]));
}

//! Windows for tests, which answer without the app.

use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use distill_local::{connection::Windows, server::serve, settings::SettingsFile};
use distill_protocol::{
    Answer, CANCELLED, Finished, Library, Progress, Refusal, Request, StartParams, Status, Work,
    method,
};
use rmcp::model::CallToolResult;
use serde_json::{Value, json};

use crate::local::Session;

/// The session of an agent, with only one window, which answers with what `answer` returns. Its
/// folder is named after `test`.
pub fn session(test: &str, answer: impl Fn(Request) -> Answer + Send + Sync + 'static) -> Session {
    let folder = format!("distill-tools-{test}-{}", std::process::id());
    let folder = std::env::temp_dir().join(folder);
    let windows = Windows::in_folder(folder.clone());
    serve(windows.listen(1.into()).unwrap(), None, answer);
    let settings = SettingsFile::at(folder.join("settings.json"));
    Session::new(windows, settings, "/nowhere/distill".into())
}

/// The session of an agent, with a single window. All its work is done once `time` has passed since the
/// first was started, except for work that was cancelled before. `started` is called with each piece of
/// work, and returns what the window answers in the end.
pub fn working(
    test: &str,
    time: Duration,
    started: impl Fn(StartParams) -> (Value, Status) + Send + Sync + 'static,
) -> Session {
    let begun = OnceLock::new();
    let finished = Mutex::new(Vec::new());
    let cancelled = Mutex::new(Vec::new());
    session(test, move |request| {
        let params = request.params.unwrap_or_default();
        let mut finished = finished.lock().unwrap();
        match &*request.method {
            method::START => {
                begun.get_or_init(Instant::now);
                let work = finished.len();
                finished.push(started(serde_json::from_value(params).unwrap()));
                Answer::Result(json!(Work { work }))
            }
            method::CANCEL => {
                cancelled.lock().unwrap().push(params);
                Answer::Result(Value::Null)
            }
            method::WORK if cancelled.lock().unwrap().contains(&params) => Answer::Error(Refusal {
                code: CANCELLED,
                message: "It was cancelled.".into(),
            }),
            method::WORK if begun.get().is_none_or(|begun| begun.elapsed() < time) => {
                Answer::Result(json!(Progress::Waiting("Exporting".into())))
            }
            method::WORK => {
                let Work { work } = serde_json::from_value(params).unwrap();
                let (answer, status) = finished[work].clone();
                let finished = Finished { answer, status };
                Answer::Result(json!(Progress::Done(finished.into())))
            }
            method => Answer::Error(Refusal {
                code: 1,
                message: format!("{method} should be started."),
            }),
        }
    })
}

/// The session of an agent, with only a window whose work is an export that takes this `time`.
pub fn exporting(test: &str, time: Duration) -> Session {
    let written = json!({ "dir": "/out", "files": ["/out/cow.stl"] });
    working(test, time, move |_| (written.clone(), Status::default()))
}

/// Longer than any test.
pub const NEVER: Duration = Duration::from_secs(60 * 60);

/// A library with nothing in it, for tests that do not read it.
pub fn empty_library() -> Library {
    Library {
        modules: Vec::new(),
        steps: Vec::new(),
    }
}

/// The blocks of `result`, which are all text.
pub fn texts(result: &CallToolResult) -> Vec<&str> {
    let blocks = result.content.iter();
    blocks
        .map(|block| &*block.as_text().unwrap().text)
        .collect()
}

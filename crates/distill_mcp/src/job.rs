//! Carries out the tools that use a window.
//!
//! The window does the work, in the order in which the calls reach it. A [`Job`] says which work to
//! ask the window about, and how to answer the agent once it is done.

use std::{
    fs,
    ops::ControlFlow,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use distill_local::{connection::WindowId, folders};
use distill_protocol::{CommandKind, Effect, Finished, Progress, WaitForSteps, Work, method};
use rmcp::model::{CallToolResult, ContentBlock};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    base64,
    local::{App, CallError},
    reply::{OUTDATED, Reply, error, text},
};

/// The fixed views that the camera tool can turn to, and the keymap action for each.
pub const VIEWS: [(&str, &str); 4] = [
    ("front", "ViewFront"),
    ("side", "ViewSide"),
    ("top", "ViewTop"),
    ("frame_all", "FrameAll"),
];

/// The start of the names of the pictures that the window writes for this server.
const PICTURE: &str = "distill-mcp-";

/// How long a picture can stay that nobody has collected.
const PICTURES_KEPT: Duration = Duration::from_secs(24 * 60 * 60);

/// Work that a window does for a tool. It is plain data, so that it can be kept as a part of a task.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    /// The window that does it, even if the agent uses another one by now.
    window: WindowId,
    work: Work,
    answer: Answer,
}

/// How a tool answers once its work is done.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Answer {
    /// With what the window answered, as text.
    Text,
    /// With what the window answered, as data.
    Data,
    /// The same, for what was measured on the model.
    Measurement,
    /// With the picture that the window writes here.
    Picture(PathBuf),
    /// With a [`Reply`] to this command, which changes the object.
    Reply(CommandKind),
}

/// How far a tool has got.
#[derive(Debug)]
pub enum Called {
    /// It is not done, and waits for this.
    Waiting(String),
    Done(CallToolResult),
}

impl Job {
    /// Has `app` start the work of the tool `name`.
    pub fn start(app: &App, name: &str, arguments: Value) -> Result<Self, CallError> {
        use WaitForSteps::{After, Before, No};
        let mut fields = match arguments {
            Value::Object(fields) => fields,
            _ => Map::new(),
        };
        let (method, steps, answer) = match name {
            "status" => {
                let waits = fields.remove("wait") == Some(true.into());
                let steps = if waits { Before } else { No };
                (method::STATUS, steps, Answer::Data)
            }
            "screenshot" => (method::SCREENSHOT, No, picture(&mut fields)),
            "render" => (method::RENDER, Before, picture(&mut fields)),
            "measure" => (method::MEASURE, Before, Answer::Measurement),
            "view" => (method::VIEW, No, Answer::Text),
            "camera" => {
                if let Some(view) = fields.remove("view") {
                    let Some((_, action)) = VIEWS.iter().find(|(name, _)| view == *name) else {
                        return Err(CallError::App(format!("There is no view {view}.")));
                    };
                    let turn = app.start(method::ACTION, json!({ "action": action }), No)?;
                    app.forget(turn);
                }
                (method::CAMERA, No, Answer::Text)
            }
            _ => {
                let Ok(kind) = name.parse::<CommandKind>() else {
                    return Err(CallError::App(format!("There is no tool {name}.")));
                };
                fields.insert("command".into(), kind.name().into());
                match kind.effect() {
                    Effect::Saves | Effect::Exports => (method::COMMAND, No, Answer::Text),
                    _ => (method::COMMAND, After, Answer::Reply(kind)),
                }
            }
        };
        Ok(Self {
            window: app.window(),
            work: app.start(method, Value::Object(fields), steps)?,
            answer,
        })
    }

    /// The window that does the work.
    pub fn window(&self) -> WindowId {
        self.window
    }

    /// Asks `app`, which is this job's window, how far it has got. If it is not done within `limit`,
    /// this returns what it waits for. Until then, it calls `waiting` again and again with that.
    /// If `waiting` breaks, this cancels the work and returns.
    pub fn result(
        &self,
        app: &App,
        limit: Option<Duration>,
        waiting: impl FnMut(&str) -> ControlFlow<()>,
    ) -> Result<Called, CallError> {
        Ok(match app.wait(self.work, limit, waiting)? {
            Progress::Waiting(why) => Called::Waiting(why),
            Progress::Done(finished) => Called::Done(self.answer.with(*finished)?),
        })
    }

    /// Cancels the work in `app`, which is this job's window. It may be too late to stop it, so
    /// [`Self::result`] says how it ended.
    pub fn cancel(&self, app: &App) -> Result<(), CallError> {
        app.cancel(self.work)
    }

    /// Removes what the window has written for this job. The result cannot be asked for again.
    pub fn clean_up(&self) {
        if let Answer::Picture(path) = &self.answer {
            _ = fs::remove_file(path);
        }
    }
}

impl Answer {
    fn with(&self, Finished { answer, status }: Finished) -> Result<CallToolResult, CallError> {
        // A broken step leaves the model as it was before.
        let is_outdated = (status.pipeline.as_ref()).is_some_and(|pipeline| pipeline.outdated);
        let mut result = match self {
            Self::Text => return Ok(text(answer)),
            Self::Data => return Ok(CallToolResult::structured(answer)),
            Self::Reply(kind) => {
                return Ok(text(json!(Reply::new(kind.effect(), answer, status))));
            }
            Self::Measurement => CallToolResult::structured(answer),
            Self::Picture(path) => {
                let picture = fs::read(path).map_err(|error| {
                    CallError::App(format!("The picture could not be read: {error}"))
                })?;
                let picture = ContentBlock::image(base64::encode(&picture), "image/png");
                CallToolResult::success(vec![picture])
            }
        };
        if is_outdated {
            result.content.push(ContentBlock::text(OUTDATED));
        }
        Ok(result)
    }
}

/// Chooses where the window writes a picture, and puts that into the parameters of the method.
fn picture(params: &mut Map<String, Value>) -> Answer {
    let now = SystemTime::now();
    remove_old_pictures(&folders::temporary(""), now);
    let path = folders::temporary(format!("{PICTURE}{}.png", uuid::Uuid::new_v4()));
    params.insert("path".into(), json!(path));
    Answer::Picture(path)
}

/// Removes the pictures in `folder` that were never collected, for example because the agent's
/// program left. Other programs use the folder too, so this only looks at our own names.
fn remove_old_pictures(folder: &Path, now: SystemTime) {
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = file.file_name();
        let is_ours =
            (name.to_str()).is_some_and(|name| name.starts_with(PICTURE) && name.ends_with(".png"));
        let is_old = || {
            let written = file.metadata().and_then(|file| file.modified());
            written.is_ok_and(|written| {
                now.duration_since(written)
                    .is_ok_and(|age| age > PICTURES_KEPT)
            })
        };
        if is_ours && is_old() {
            _ = fs::remove_file(file.path());
        }
    }
}

/// How an agent hears that a tool failed. To MCP, this is a result like any other.
pub fn failed(failure: &CallError) -> CallToolResult {
    error(failure.to_string())
}

#[cfg(test)]
mod tests;

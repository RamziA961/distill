//! Calls the app's control server, over the local socket of one of its windows, and keeps track
//! of which window the agent uses.

use std::{
    env, io,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use distill_protocol::{
    Library, NOT_READY,
    connection::{Answer, Request, WindowId, Windows},
    method,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::launch;

/// Says which window to use when several are open.
const WINDOW: &str = "DISTILL_WINDOW";

/// How long to wait for an answer. An export reads the field back from the GPU and writes files
/// before it answers.
const PATIENCE: Duration = Duration::from_secs(120);

/// How long to wait for each window when listing them. A busy one is listed without its object.
const LIST_PATIENCE: Duration = Duration::from_secs(2);

/// Why a call gave no result.
#[derive(Debug, thiserror::Error)]
pub enum CallError {
    /// No window is open that agents can connect to.
    #[error("No distill window is open. The tools `new`, `open` and `import` open one.")]
    NotRunning,
    /// The window that was used or asked for is closed. Another is not used in its place, as the
    /// changes would go to an object that was not meant.
    #[error(
        "The distill window {0} is closed. Use the tool `windows` to see which are open, and to \
         choose one or open a new one."
    )]
    Closed(WindowId),
    /// A new window did not open.
    #[error("A distill window could not be opened. {0}")]
    Launch(String),
    /// Several windows are open, and nothing says which one to use.
    #[error(
        "Several distill windows are open: {0}. Choose one with the tool `windows`, or by setting \
         {WINDOW} to its number."
    )]
    Several(String),
    /// What says which window to use is not the number of one.
    #[error("{WINDOW} is set to {0:?}, which is not the number of a window.")]
    NotAWindow(String),
    /// The app answered with an error, such as a command it could not carry out.
    #[error("{0}")]
    App(String),
    /// The app cannot carry out the command until its steps have run.
    #[error("{0}")]
    NotReady(String),
    /// The answer could not be read.
    #[error("The app's answer could not be read: {0}")]
    Broken(String),
}

impl From<io::Error> for CallError {
    fn from(error: io::Error) -> Self {
        Self::Broken(error.to_string())
    }
}

/// A window of the app. One tool call may need several requests, which should all go to the same
/// window even if others open or close in the meantime.
#[derive(Debug)]
pub struct App {
    windows: Windows,
    window: WindowId,
}

impl App {
    /// The window that `DISTILL_WINDOW` names, or else the only one.
    pub fn find() -> Result<Self, CallError> {
        let windows = Windows::users().ok_or(CallError::NotRunning)?;
        let window = choose(asked_for()?, &windows.open()?)?;
        Ok(Self { windows, window })
    }

    /// Calls `method` with `params` and returns its result.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, CallError> {
        self.call_within(PATIENCE, method, params)
    }

    fn call_within(
        &self,
        patience: Duration,
        method: &str,
        mut params: Value,
    ) -> Result<Value, CallError> {
        if method == method::COMMAND
            && let Ok(folder) = env::current_dir()
        {
            start_paths_at(&folder, &mut params);
        }
        let request = Request {
            method: method.to_string(),
            params: Some(params),
        };
        let connection = self.windows.connect(self.window)?;
        match connection.call(request, patience)? {
            Answer::Result(result) => Ok(result),
            Answer::Error(error) if error.code == NOT_READY => {
                Err(CallError::NotReady(error.message))
            }
            Answer::Error(error) => Err(CallError::App(error.message)),
        }
    }
}

/// Makes the paths of `command` absolute. Relative ones start at `folder`, where the client runs.
/// The app would start them at the folder it runs in itself, which the client does not know.
fn start_paths_at(folder: &Path, command: &mut Value) {
    for field in ["path", "dir"] {
        if let Some(Value::String(path)) = command.get_mut(field) {
            *path = folder.join(&*path).to_string_lossy().into_owned();
        }
    }
}

/// What one agent works with: the pages it can read, and the window it uses.
pub struct Session {
    pub library: Library,
    windows: Windows,
    /// The app's program, which opens new windows.
    program: PathBuf,
    /// The window that the agent uses, once it has used one. Holding the lock while a window
    /// opens keeps two calls at once from opening two.
    used: Mutex<Option<WindowId>>,
}

/// What to do about the windows.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowsParams {
    /// The window to use from now on.
    #[serde(default, rename = "use")]
    pub choose: Option<WindowId>,
    /// Opens a new window and uses it.
    #[serde(default)]
    pub new: bool,
}

impl Session {
    pub fn new(library: Library, windows: Windows, program: PathBuf) -> Self {
        Self {
            library,
            windows,
            program,
            used: Mutex::default(),
        }
    }

    /// The window to use: the same one as before, or else the one that `DISTILL_WINDOW` names or
    /// the only one that is open. If none is open, `opens` says whether to open one.
    pub fn app(&self, opens: bool) -> Result<App, CallError> {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = match *used {
            Some(window) => Some(window),
            None => asked_for()?,
        };
        let window = match choose(asked, &self.windows.open()?) {
            Err(CallError::NotRunning) if opens => self.launch()?,
            Err(CallError::Several(_)) => {
                return Err(CallError::Several(self.described()?));
            }
            window => window?,
        };
        *used = Some(window);
        Ok(self.window(window))
    }

    /// Chooses or opens a window if `params` ask for it, and lists all that are open.
    pub fn windows(&self, params: WindowsParams) -> Result<Value, CallError> {
        let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        match params {
            WindowsParams {
                choose: Some(_),
                new: true,
            } => {
                return Err(CallError::App(
                    "Either use a window that is open or open a new one, not both.".into(),
                ));
            }
            WindowsParams { new: true, .. } => *used = Some(self.launch()?),
            WindowsParams {
                choose: Some(window),
                ..
            } => *used = Some(choose(Some(window), &self.windows.open()?)?),
            _ => {}
        }
        let windows: Vec<Value> = self
            .listed()?
            .into_iter()
            .map(|(window, status)| {
                let object = status.as_ref().map(|status| &status["object"]);
                let field = |name: &str| object.map_or(&Value::Null, |object| &object[name]);
                json!({
                    "id": window,
                    "used": *used == Some(window),
                    "answers": status.is_some(),
                    "object": field("name"),
                    "path": field("path"),
                    "unsaved": field("unsaved"),
                })
            })
            .collect();
        Ok(json!({ "windows": windows }))
    }

    fn window(&self, window: WindowId) -> App {
        App {
            windows: self.windows.clone(),
            window,
        }
    }

    /// Opens a window, and waits for it to draw its first frame, when it answers.
    fn launch(&self) -> Result<WindowId, CallError> {
        let window = launch::window(Command::new(&self.program), &self.windows)?;
        self.window(window).call(method::STATUS, json!({}))?;
        Ok(window)
    }

    /// Every open window with its status, or none if it is too busy to answer.
    fn listed(&self) -> Result<Vec<(WindowId, Option<Value>)>, CallError> {
        let status = |window| {
            let app = self.window(window);
            let status = app.call_within(LIST_PATIENCE, method::STATUS, json!({}));
            (window, status.ok())
        };
        Ok(self.windows.open()?.into_iter().map(status).collect())
    }

    /// The open windows in words, such as `12 (cow.distill), 34 (nothing)`.
    fn described(&self) -> Result<String, CallError> {
        let windows = self.listed()?.into_iter().map(|(window, status)| {
            let object = status.as_ref().and_then(|s| s["object"]["name"].as_str());
            format!("{window} ({})", object.unwrap_or("nothing"))
        });
        Ok(windows.collect::<Vec<_>>().join(", "))
    }
}

/// The window that `DISTILL_WINDOW` asks for, if it is set.
fn asked_for() -> Result<Option<WindowId>, CallError> {
    asked(env::var(WINDOW).ok().as_deref())
}

/// The window that `value`, from the environment, asks for. A value that names none is an error,
/// as the changes would otherwise go to a window that was not meant.
fn asked(value: Option<&str>) -> Result<Option<WindowId>, CallError> {
    match value.map(str::trim) {
        None | Some("") => Ok(None),
        Some(id) => id
            .parse()
            .map(Some)
            .map_err(|_| CallError::NotAWindow(id.to_string())),
    }
}

/// The window to use of those that are `open`: the one `asked` for, or else the only one.
fn choose(asked: Option<WindowId>, open: &[WindowId]) -> Result<WindowId, CallError> {
    match (asked, open) {
        (Some(asked), _) if open.contains(&asked) => Ok(asked),
        (Some(asked), _) => Err(CallError::Closed(asked)),
        (None, [only]) => Ok(*only),
        (None, []) => Err(CallError::NotRunning),
        (None, _) => {
            let ids: Vec<_> = open.iter().map(WindowId::to_string).collect();
            Err(CallError::Several(ids.join(", ")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_only_window_is_used_unless_another_is_asked_for() {
        let [one, two, gone] = ["1", "2", "3"].map(|id| id.parse().unwrap());
        assert!(matches!(choose(None, &[]), Err(CallError::NotRunning)));
        assert_eq!(choose(None, &[one]).unwrap(), one);
        assert_eq!(choose(Some(two), &[one, two]).unwrap(), two);
        let error = choose(None, &[one, two]).unwrap_err().to_string();
        assert!(error.contains("1, 2"), "{error}");
        assert_eq!(asked(None).unwrap(), None);
        assert_eq!(asked(Some("")).unwrap(), None);
        assert_eq!(asked(Some(" 2 ")).unwrap(), Some(two));
        assert!(matches!(asked(Some("2,")), Err(CallError::NotAWindow(_))));
        // A window that was asked for and has closed is not swapped for another.
        assert!(matches!(
            choose(Some(gone), &[one]),
            Err(CallError::Closed(_))
        ));
    }

    #[test]
    fn relative_paths_start_where_the_client_runs() {
        let folder = env::temp_dir();
        let mut command = json!({ "path": "cow.obj", "dir": folder.join("out"), "name": "cow" });
        start_paths_at(&folder, &mut command);
        let expected = json!({
            "path": folder.join("cow.obj"),
            "dir": folder.join("out"),
            "name": "cow",
        });
        assert_eq!(command, expected);
    }

    /// Opens a window that answers everything with a status in which `object` is open.
    fn open(windows: &Windows, id: u32, object: &'static str) {
        let window = windows.listen(id.into()).unwrap();
        std::thread::spawn(move || {
            while let Ok(mut client) = window.accept() {
                while let Ok(Some(_)) = client.receive::<Request>() {
                    let status = json!({ "object": { "name": object, "unsaved": true } });
                    _ = client.send(&Answer::Result(status));
                }
            }
        });
    }

    /// The session of an agent, with a folder of its own for the windows.
    fn session(name: &str) -> Session {
        let folder = format!("distill-mcp-{name}-{}", std::process::id());
        let windows = Windows::in_folder(env::temp_dir().join(folder));
        let library = Library {
            modules: Vec::new(),
            steps: Vec::new(),
        };
        Session::new(library, windows, "/nowhere/distill".into())
    }

    #[test]
    fn an_agent_keeps_its_window_when_others_open() {
        let session = session("keeps");
        assert!(matches!(session.app(false), Err(CallError::NotRunning)));
        open(&session.windows, 1, "cow");
        assert_eq!(session.app(false).unwrap().window, 1.into());
        open(&session.windows, 2, "bunny");
        assert_eq!(session.app(false).unwrap().window, 1.into());
        session
            .windows(WindowsParams {
                choose: Some(2.into()),
                new: false,
            })
            .unwrap();
        assert_eq!(session.app(false).unwrap().window, 2.into());
        // Not even a command that may open a window replaces one that has closed.
        *session.used.lock().unwrap() = Some(3.into());
        assert!(matches!(session.app(true), Err(CallError::Closed(_))));
    }

    #[test]
    fn an_agent_chooses_between_windows_by_what_is_open_in_them() {
        let session = session("chooses");
        open(&session.windows, 1, "cow");
        open(&session.windows, 2, "bunny");
        let error = session.app(true).unwrap_err().to_string();
        assert!(error.contains("1 (cow), 2 (bunny)"), "{error}");
        let listed = session.windows(WindowsParams::default()).unwrap();
        assert_eq!(listed["windows"][1]["object"], "bunny");
        assert_eq!(listed["windows"][1]["used"], false);
        let both = WindowsParams {
            choose: Some(1.into()),
            new: true,
        };
        assert!(session.windows(both).is_err());
    }

    #[test]
    fn a_window_only_opens_for_what_needs_one() {
        let session = session("opens");
        assert!(matches!(session.app(false), Err(CallError::NotRunning)));
        assert!(matches!(session.app(true), Err(CallError::Launch(_))));
    }
}

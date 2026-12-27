//! Finds a window of the app and calls its control server, over the window's local socket.

use std::{env, io, path::Path, time::Duration};

use distill_protocol::{
    NOT_READY,
    connection::{Answer, Request, WindowId, Windows},
    method,
};
use serde_json::Value;

/// Says which window to use when several are open.
const WINDOW: &str = "DISTILL_WINDOW";

/// How long to wait for an answer. An export reads the field back from the GPU and writes files
/// before it answers.
const PATIENCE: Duration = Duration::from_secs(120);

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
    pub(super) windows: Windows,
    pub(super) window: WindowId,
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

    /// Does the same, but waits for at most `patience`.
    pub(super) fn call_within(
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

/// The window that `DISTILL_WINDOW` asks for, if it is set.
pub(super) fn asked_for() -> Result<Option<WindowId>, CallError> {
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
pub(super) fn choose(asked: Option<WindowId>, open: &[WindowId]) -> Result<WindowId, CallError> {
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
    use serde_json::json;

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
}

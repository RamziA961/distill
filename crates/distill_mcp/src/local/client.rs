//! Finds a window of the app and calls its control server, over the window's local socket.

use std::{
    env, io,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use distill_local::{
    connection::{WindowId, Windows},
    settings::AGENTS_OFF,
};
use distill_protocol::{Answer, ExportParams, NOT_READY, Request, method};
use serde_json::Value;

/// How long to wait for an answer. The app answers in its next frame, which can take long while the
/// computer is busy.
const PATIENCE: Duration = Duration::from_secs(120);

/// How long to wait before asking again whether something is done.
const ASK_AGAIN: Duration = Duration::from_millis(50);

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
        "Several distill windows are open: {0}. Choose one with the tool `windows`, or with \
         `--window` in `distill call`."
    )]
    Several(String),
    /// The user has turned off agents.
    #[error("{AGENTS_OFF}")]
    TurnedOff,
    /// The settings could not be read. Agents may be turned off in them, so nothing is done.
    #[error(
        "The user's settings for distill could not be read, so agents cannot use it: {0}. Ask the \
         user to look at the settings, with the gear in distill's top bar."
    )]
    Settings(io::Error),
    /// As many windows are open as the user allows.
    #[error(
        "{0} distill windows are open, and the user's settings do not let agents open more than \
         {1}. Use one that is open, with the tool `windows`. If you need another, ask the user \
         to close one or to raise the limit in distill's settings."
    )]
    TooMany(usize, usize),
    /// The app answered with an error, such as a command it could not carry out.
    #[error("{0}")]
    App(String),
    /// The app cannot carry out the command until something else is done, such as its steps.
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
    /// The window `asked` for, or else the only one.
    pub fn find(asked: Option<WindowId>) -> Result<Self, CallError> {
        let windows = Windows::users().ok_or(CallError::NotRunning)?;
        let window = choose(asked, &windows.open()?)?;
        Ok(Self { windows, window })
    }

    /// Calls `method` with `params` and returns its result.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, CallError> {
        self.call_within(PATIENCE, method, params)
    }

    /// Carries out `command` and returns its final outcome. If the app is not ready for it, such as
    /// while another export is under way, this tries again for up to [`PATIENCE`]. If the command
    /// starts an export, it waits until that is done. While it waits, it calls `waiting` again and
    /// again with the reason.
    ///
    /// There is no time limit on an export that has started, because a large model can take long,
    /// and the export would go on anyway. If the window closes, asking it fails.
    pub fn command(
        &self,
        command: Value,
        mut waiting: impl FnMut(&str),
    ) -> Result<Value, CallError> {
        let started = Instant::now();
        let outcome = loop {
            match self.call(method::COMMAND, command.clone()) {
                Err(CallError::NotReady(why)) if started.elapsed() < PATIENCE => waiting(&why),
                answer => break answer?,
            }
            thread::sleep(ASK_AGAIN);
        };
        if serde_json::from_value::<ExportParams>(outcome.clone()).is_err() {
            return Ok(outcome);
        }
        loop {
            let written = self.call(method::EXPORT, outcome.clone())?;
            if !written.is_null() {
                return Ok(written);
            }
            waiting("Exporting");
            thread::sleep(ASK_AGAIN);
        }
    }

    /// Does the same as [`Self::call`], but waits for at most `patience`.
    pub(super) fn call_within(
        &self,
        patience: Duration,
        method: &str,
        params: Value,
    ) -> Result<Value, CallError> {
        let request = Request {
            method: method.to_string(),
            params: Some(params),
            folder: current_folder(),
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

/// The folder that this runs in. One that is not Unicode cannot be sent, so then the app refuses
/// relative paths, and everything else works.
fn current_folder() -> Option<PathBuf> {
    env::current_dir()
        .ok()
        .filter(|folder| folder.to_str().is_some())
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
    use super::*;

    #[test]
    fn the_only_window_is_used_unless_another_is_asked_for() {
        let [one, two, gone] = ["1", "2", "3"].map(|id| id.parse().unwrap());
        assert!(matches!(choose(None, &[]), Err(CallError::NotRunning)));
        assert_eq!(choose(None, &[one]).unwrap(), one);
        assert_eq!(choose(Some(two), &[one, two]).unwrap(), two);
        let error = choose(None, &[one, two]).unwrap_err().to_string();
        assert!(error.contains("1, 2"), "{error}");
        // A window that was asked for and has closed is not swapped for another.
        assert!(matches!(
            choose(Some(gone), &[one]),
            Err(CallError::Closed(_))
        ));
    }
}

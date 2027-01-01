//! Finds a window of the app and calls its control server, over the window's local socket.

use std::{
    env, io,
    ops::ControlFlow,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use distill_local::{
    connection::{WindowId, Windows},
    settings::AGENTS_OFF,
};
use distill_protocol::{
    Answer, CANCELLED, Progress, Request, StartParams, WaitForSteps, Work, method,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::unfinished::Unfinished;

/// How long to wait for an answer. The app answers in its next frame, which can take long while the
/// computer is busy.
const PATIENCE: Duration = Duration::from_secs(120);

/// How long to wait when a missing answer does no harm, because the question can be asked again or the
/// answer is not needed.
const SHORT_PATIENCE: Duration = Duration::from_secs(2);

/// How long to wait before asking again whether work is done.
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
    /// The work was cancelled before it was done.
    #[error("{0}")]
    Cancelled(String),
    /// The window did not answer in time. It has received the request and may still carry it out.
    #[error("The distill window is too busy to answer.")]
    Busy,
    /// The answer could not be read.
    #[error("The app's answer could not be read: {0}")]
    Broken(String),
}

impl From<io::Error> for CallError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::TimedOut => Self::Busy,
            _ => Self::Broken(error.to_string()),
        }
    }
}

/// A window of the app. One tool call may need several requests, which should all go to the same
/// window even if others open or close in the meantime.
#[derive(Debug)]
pub struct App {
    pub(super) windows: Windows,
    pub(super) window: WindowId,
    /// The work that was started here and has not ended yet.
    pub(super) unfinished: Unfinished,
}

impl App {
    /// The window `asked` for, or else the only one.
    pub fn find(asked: Option<WindowId>) -> Result<Self, CallError> {
        let windows = Windows::users().ok_or(CallError::NotRunning)?;
        let window = choose(asked, &windows.open()?)?;
        Ok(Self {
            windows,
            window,
            unfinished: Unfinished::default(),
        })
    }

    /// Which window this is.
    pub fn window(&self) -> WindowId {
        self.window
    }

    /// Whether the window is still open.
    pub fn is_open(&self) -> bool {
        (self.windows.open()).is_ok_and(|open| open.contains(&self.window))
    }

    /// Calls `method` with `params` and returns its result.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, CallError> {
        self.call_within(PATIENCE, method, params)
    }

    /// Has the window call `method` when its turn comes, after everything that was started before.
    /// This does not wait for it. `steps` says whether the work includes waiting for the steps.
    pub fn start(
        &self,
        method: &str,
        params: Value,
        steps: WaitForSteps,
    ) -> Result<Work, CallError> {
        let params = StartParams {
            method: method.into(),
            params: Some(params),
            steps,
        };
        let work = self.ask(PATIENCE, method::START, params)?;
        self.unfinished.add(self.window, work);
        Ok(work)
    }

    /// Asks the window to cancel `work`. It may be too late to stop it, so [`Self::wait`] says how it
    /// ended. This only fails if the window cannot be reached.
    pub fn cancel(&self, work: Work) -> Result<(), CallError> {
        match self.ask(SHORT_PATIENCE, method::CANCEL, work) {
            // A busy window has received the request, and cancels the work once its frame is done.
            Ok(()) | Err(CallError::Busy) => {
                self.forget(work);
                Ok(())
            }
            Err(failure) => Err(failure),
        }
    }

    /// Removes `work` from the list of unfinished work, so that it is not cancelled when the agent
    /// leaves.
    pub fn forget(&self, work: Work) {
        self.unfinished.remove(self.window, work);
    }

    /// Waits until `work` is done and returns its result. If that takes longer than `limit`, this
    /// returns what the work is waiting for instead.
    ///
    /// While it waits, it calls `waiting` again and again with what the work is waiting for. If
    /// `waiting` breaks, this cancels the work and returns.
    pub fn wait(
        &self,
        work: Work,
        limit: Option<Duration>,
        mut waiting: impl FnMut(&str) -> ControlFlow<()>,
    ) -> Result<Progress, CallError> {
        let started = Instant::now();
        loop {
            let left = limit.map(|limit| limit.saturating_sub(started.elapsed()));
            let patience = left.map_or(PATIENCE, |left| left.max(SHORT_PATIENCE));
            let progress = match self.ask(patience, method::WORK, work) {
                // With a limit, the caller can ask again later.
                Err(busy @ CallError::Busy) if limit.is_some() => {
                    Ok(Progress::Waiting(busy.to_string()))
                }
                progress => progress,
            };
            let why = match &progress {
                Ok(Progress::Waiting(why)) => why.clone(),
                // The window may still be doing the work, so it stays on the list.
                Err(failure @ (CallError::Busy | CallError::Broken(_))) => failure.to_string(),
                _ => {
                    self.forget(work);
                    return progress;
                }
            };
            if waiting(&why).is_break() {
                self.cancel(work)?;
                return Err(CallError::Cancelled("The call was cancelled.".into()));
            }
            if left.is_some_and(|left| left.is_zero()) || progress.is_err() {
                return progress;
            }
            thread::sleep(ASK_AGAIN);
        }
    }

    /// Calls `method`, with its own types for the parameters and the answer.
    fn ask<T: DeserializeOwned>(
        &self,
        patience: Duration,
        method: &str,
        params: impl Serialize,
    ) -> Result<T, CallError> {
        let answer = self.call_within(patience, method, json!(params))?;
        serde_json::from_value(answer).map_err(|error| CallError::Broken(error.to_string()))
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
            Answer::Error(error) if error.code == CANCELLED => {
                Err(CallError::Cancelled(error.message))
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

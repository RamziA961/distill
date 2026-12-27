//! Calls the app's control server, over the local socket of one of its windows.

use std::{io, time::Duration};

use distill_protocol::{
    NOT_READY,
    connection::{Answer, Request, WindowId, Windows},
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
    #[error("distill is not open. Start it, for example with `distill open <object or mesh>`.")]
    NotRunning,
    /// Several windows are open, and nothing says which one to use.
    #[error(
        "Several distill windows are open: {0}. Set {WINDOW} to one of them, or close the others."
    )]
    Several(String),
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

/// Calls `method` with `params` and returns its result.
pub fn call(method: &str, params: Value) -> Result<Value, CallError> {
    let windows = Windows::users().ok_or(CallError::NotRunning)?;
    let asked = std::env::var(WINDOW).ok().and_then(|id| id.parse().ok());
    let mut window = windows.connect(choose(asked, &windows.open()?)?)?;
    let request = Request {
        method: method.to_string(),
        params: Some(params),
    };
    match window.call(&request, PATIENCE)? {
        Answer::Result(result) => Ok(result),
        Answer::Error(error) if error.code == NOT_READY => Err(CallError::NotReady(error.message)),
        Answer::Error(error) => Err(CallError::App(error.message)),
    }
}

/// The window to use of those that are `open`: the one `asked` for, or else the only one.
fn choose(asked: Option<WindowId>, open: &[WindowId]) -> Result<WindowId, CallError> {
    match (asked, open) {
        (Some(asked), _) if open.contains(&asked) => Ok(asked),
        (None, [only]) => Ok(*only),
        (_, []) => Err(CallError::NotRunning),
        _ => {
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
            Err(CallError::Several(_))
        ));
    }
}

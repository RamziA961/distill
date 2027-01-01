//! The error that the app gives to the user, or to an agent, when it cannot do what they asked.

/// Why the app could not do what was asked, as a sentence that can be shown as it is.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct UserError {
    message: String,
    kind: ErrorKind,
}

/// The kind of an error, which tells an agent what to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The request cannot be carried out, so asking again does not help.
    Failed,
    /// Something is still under way, such as the steps. The same request will work once that is done.
    NotReady,
    /// The work was cancelled, so there is nothing to do.
    #[cfg(not(target_family = "wasm"))]
    Cancelled,
}

impl UserError {
    pub fn new(message: impl Into<String>) -> Self {
        Self::of_kind(ErrorKind::Failed, message)
    }

    /// An error for a request that has to wait until something is done, such as the steps.
    pub fn not_ready(message: impl Into<String>) -> Self {
        Self::of_kind(ErrorKind::NotReady, message)
    }

    /// An error for work that was cancelled before it was done.
    #[cfg(not(target_family = "wasm"))]
    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::of_kind(ErrorKind::Cancelled, message)
    }

    fn of_kind(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind,
        }
    }

    /// Whether the same request will work once what is under way is done.
    pub fn is_not_ready(&self) -> bool {
        self.kind == ErrorKind::NotReady
    }

    /// What kind of error this is. Only agents need to know, and there are none in a browser.
    #[cfg(not(target_family = "wasm"))]
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }
}

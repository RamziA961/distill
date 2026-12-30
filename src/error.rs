//! The error that the app gives to the user, or to an agent, when it cannot do what they asked.

/// Why the app could not do what was asked, as a sentence that can be shown as it is.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct UserError {
    message: String,
    /// Whether the only problem is that something is still under way, such as the steps. The same
    /// request will then work once that is done.
    not_ready: bool,
}

impl UserError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            not_ready: false,
        }
    }

    /// An error for a request that has to wait until something is done, such as the steps.
    pub fn not_ready(message: impl Into<String>) -> Self {
        Self {
            not_ready: true,
            ..Self::new(message)
        }
    }

    /// Whether the same request will work once what is under way is done.
    pub fn is_not_ready(&self) -> bool {
        self.not_ready
    }
}

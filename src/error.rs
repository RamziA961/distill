//! The error for something that the user or an agent asked for and that could not be done.

/// Why something could not be done, as a sentence to show to whoever asked for it.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct UserError {
    message: String,
    /// Whether it will work once the steps have run. It should then be tried again.
    not_ready: bool,
}

impl UserError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            not_ready: false,
        }
    }

    pub fn not_ready(message: impl Into<String>) -> Self {
        Self {
            not_ready: true,
            ..Self::new(message)
        }
    }

    pub fn is_not_ready(&self) -> bool {
        self.not_ready
    }
}

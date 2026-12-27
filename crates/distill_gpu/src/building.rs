//! Something the GPU was asked to build from a script, before it is known whether the GPU
//! accepts it.

use std::{
    pin::Pin,
    sync::{Mutex, OnceLock, PoisonError},
    task::{Context, Poll, Waker},
};

use crate::ScriptError;

type Refusal = Pin<Box<dyn Future<Output = Option<wgpu::Error>> + Send>>;

/// A `T` built from a script, which the GPU may refuse. On a desktop, the GPU says so at once.
/// In a browser, the answer arrives some time later, after the page has given it a chance to.
pub struct Building<T> {
    built: T,
    verdict: OnceLock<Result<(), ScriptError>>,
    /// Asked until it answers. The answer is then stored in `verdict`.
    refusal: Mutex<Refusal>,
}

impl<T> Building<T> {
    /// Wraps `built`. It counts as refused if `scope`, in which it was built, caught an error.
    pub(crate) fn new(built: T, scope: wgpu::ErrorScopeGuard) -> Self {
        Self {
            built,
            verdict: OnceLock::new(),
            refusal: Mutex::new(Box::pin(scope.pop())),
        }
    }

    /// Turns what was built into something else with `make`, and keeps the same verdict.
    pub(crate) fn map<U>(self, make: impl FnOnce(T) -> U) -> Building<U> {
        Building {
            built: make(self.built),
            verdict: self.verdict,
            refusal: self.refusal,
        }
    }

    /// What was built, or why the GPU refused it. It is `None` until the GPU has answered, which
    /// this does not wait for.
    pub fn poll(&self) -> Option<Result<&T, ScriptError>> {
        if self.verdict.get().is_none() {
            let mut refusal = self.refusal.lock().unwrap_or_else(PoisonError::into_inner);
            // The answer is only given once, and another thread may have received it in the
            // meantime.
            if self.verdict.get().is_none()
                && let Poll::Ready(error) =
                    (refusal.as_mut()).poll(&mut Context::from_waker(Waker::noop()))
            {
                _ = self.verdict.set(match error {
                    Some(error) => Err(ScriptError::Pipeline(error.to_string())),
                    None => Ok(()),
                });
            }
        }
        let verdict = self.verdict.get()?;
        Some(verdict.clone().map(|()| &self.built))
    }

    /// What was built, unless the GPU has already refused it. Use this for a script that is
    /// known to work, or where the GPU answers at once.
    pub fn unless_refused(self) -> Result<T, ScriptError> {
        if let Some(Err(error)) = self.poll() {
            return Err(error);
        }
        Ok(self.built)
    }
}

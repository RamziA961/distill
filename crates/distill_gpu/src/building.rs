//! What the GPU was asked to build of a script, until it says whether it takes it.

use std::{
    pin::Pin,
    sync::{Mutex, OnceLock, PoisonError},
    task::{Context, Poll, Waker},
};

use crate::ScriptError;

type Refusal = Pin<Box<dyn Future<Output = Option<wgpu::Error>> + Send>>;

/// A `T` built of a script, which the GPU may refuse. It says so at once on a desktop, but in
/// a browser only some time after, once the page has let it.
pub struct Building<T> {
    built: T,
    verdict: OnceLock<Result<(), ScriptError>>,
    /// Asked until it answers, which is then the verdict.
    refusal: Mutex<Refusal>,
}

impl<T> Building<T> {
    /// `built`, refused if `scope`, which it was built within, caught an error.
    pub(crate) fn new(built: T, scope: wgpu::ErrorScopeGuard) -> Self {
        Self {
            built,
            verdict: OnceLock::new(),
            refusal: Mutex::new(Box::pin(scope.pop())),
        }
    }

    /// This, with `make` made of what was built.
    pub(crate) fn map<U>(self, make: impl FnOnce(T) -> U) -> Building<U> {
        Building {
            built: make(self.built),
            verdict: self.verdict,
            refusal: self.refusal,
        }
    }

    /// What was built, or why the GPU refuses it; `None` until the GPU has said. Does not
    /// wait for it.
    pub fn poll(&self) -> Option<Result<&T, ScriptError>> {
        if self.verdict.get().is_none() {
            let mut refusal = self.refusal.lock().unwrap_or_else(PoisonError::into_inner);
            // Another thread may have had the answer meanwhile, which is given once.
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

    /// What was built, unless the GPU has refused it already: for a script known to be good,
    /// and wherever the GPU says at once.
    pub fn unless_refused(self) -> Result<T, ScriptError> {
        if let Some(Err(error)) = self.poll() {
            return Err(error);
        }
        Ok(self.built)
    }
}

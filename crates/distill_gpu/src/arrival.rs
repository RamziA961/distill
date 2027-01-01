//! Waits for an answer from the GPU.

use std::{
    future::poll_fn,
    sync::{Arc, OnceLock},
    task::Poll,
};

use atomic_waker::AtomicWaker;

use crate::ReadbackError;

/// An answer from the GPU that may not have arrived yet. wgpu reports one by calling a function, and
/// that function should call [`Self::set`]. Clones wait for the same answer.
#[derive(Clone, Debug)]
pub(crate) struct Arrival<T>(Arc<Shared<T>>);

#[derive(Debug)]
struct Shared<T> {
    answer: OnceLock<T>,
    waiting: AtomicWaker,
}

/// Whether the CPU can read a buffer, or why it cannot.
pub(crate) type Mapped = Arrival<Result<(), wgpu::BufferAsyncError>>;

impl<T> Arrival<T> {
    pub fn new() -> Self {
        Self(Arc::new(Shared {
            answer: OnceLock::new(),
            waiting: AtomicWaker::new(),
        }))
    }

    /// Hands over the answer, and wakes the task that waits for it. Only the first answer counts.
    pub fn set(&self, answer: T) {
        _ = self.0.answer.set(answer);
        self.0.waiting.wake();
    }

    /// The answer, if it has arrived.
    pub fn get(&self) -> Option<&T> {
        self.0.answer.get()
    }

    /// Holds up this thread until the answer has arrived. A browser does not allow that.
    pub fn block(&self) -> &T {
        self.0.answer.wait()
    }

    /// Waits for the answer without holding up the page in a browser. On a desktop, this holds up the
    /// thread, because wgpu only reports answers while something waits for the GPU.
    pub async fn wait(&self, device: &wgpu::Device) -> Result<&T, ReadbackError> {
        // In a browser, this returns at once.
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(ReadbackError::Poll)?;
        // On a desktop, another thread that uses the GPU may still be about to report the answer.
        Ok(self.arrived().await)
    }

    /// Waits until something else reports the answer. Only one task can wait at a time.
    async fn arrived(&self) -> &T {
        poll_fn(|context| {
            self.0.waiting.register(context.waker());
            self.get().map_or(Poll::Pending, Poll::Ready)
        })
        .await
    }
}

impl Mapped {
    /// Asks for `buffer` to be made readable, once the GPU has done the work submitted so far.
    pub fn map(&self, buffer: &wgpu::Buffer) {
        let mapped = self.clone();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| mapped.set(result));
    }
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Duration};

    use futures_lite::future::block_on;

    use super::*;

    #[test]
    fn a_task_that_waits_is_woken_by_the_answer() {
        let arrival = Arrival::new();
        let sent = arrival.clone();
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            sent.set(1);
            sent.set(2);
        });
        assert_eq!(arrival.get(), None);
        assert_eq!(block_on(arrival.arrived()), &1);
        sender.join().unwrap();
    }
}

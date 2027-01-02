//! Long work where there are threads.

use futures_lite::future::{block_on, yield_now};

/// Calls `item` for each number below `count`, and returns the results in order. This is
/// [`each`](super::each), as the window draws on another thread.
pub async fn each_with_pauses<T: Send>(count: u32, item: impl Fn(u32) -> T + Sync) -> Vec<T> {
    super::each(count, item)
}

/// Runs `first` and `second` at the same time, and returns both results.
pub async fn both_with_pauses<A, B: Send>(
    first: impl FnOnce() -> A,
    second: impl Future<Output = B> + Send,
) -> (A, B) {
    super::both(first, || block_on(second))
}

/// Lets others go on for a moment. If the work is dropped meanwhile, it stops here.
pub async fn pause() {
    yield_now().await;
}

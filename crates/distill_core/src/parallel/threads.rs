//! Shares work where there are threads. The window draws on a thread of its own, so nothing here has to
//! pause for it.

use std::thread;

use futures_lite::future::{block_on, yield_now};

/// How many threads can work at the same time. In a browser, this is one.
pub fn threads() -> u32 {
    thread::available_parallelism().map_or(1, |threads| threads.get() as u32)
}

/// Runs `first` and `second` at the same time, and returns both results. In a browser, it runs one
/// after the other.
pub fn both<A, B: Send>(first: impl FnOnce() -> A, second: impl FnOnce() -> B + Send) -> (A, B) {
    thread::scope(|scope| {
        let second = scope.spawn(second);
        let first = first();
        (first, second.join().expect("the work does not panic"))
    })
}

/// Calls `item` for each number below `count`, spread over all the CPU's threads, and returns the
/// results in order. In a browser, it calls them one after another.
pub fn each<T: Send>(count: u32, item: impl Fn(u32) -> T + Sync) -> Vec<T> {
    let per_thread = count.div_ceil(threads()).max(1);
    thread::scope(|scope| {
        let workers: Vec<_> = (0..count)
            .step_by(per_thread as usize)
            .map(|start| {
                let item = &item;
                scope.spawn(move || {
                    (start..(start + per_thread).min(count))
                        .map(item)
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("the work does not panic"))
            .collect()
    })
}

/// The same as [`each`]. In a browser, it can pause after each call, so that the page can draw.
pub async fn each_with_pauses<T: Send>(count: u32, item: impl Fn(u32) -> T + Sync) -> Vec<T> {
    each(count, item)
}

/// The same as [`both`]. In a browser, it can pause between the two, and wherever `second` does, so
/// that the page can draw.
pub async fn both_with_pauses<A, B: Send>(
    first: impl FnOnce() -> A,
    second: impl Future<Output = B> + Send,
) -> (A, B) {
    both(first, || block_on(second))
}

/// Lets others go on for a moment. If the work is dropped meanwhile, it stops here. In a browser, this
/// lets the page draw and respond, if it has not done so for a while.
pub async fn pause() {
    yield_now().await;
}

//! Long work in a browser. It runs on the page's own thread, so the page can only draw and respond
//! when the work pauses.

use std::{cell::Cell, time::Duration};

use js_sys::Promise;
use wasm_bindgen_futures::JsFuture;
use web_time::Instant;

/// How long the page may go without drawing. Shorter would look smoother, but each pause takes a few
/// milliseconds.
const HELD_UP: Duration = Duration::from_millis(30);

/// Calls `item` for each number below `count`, and returns the results in order. It can [`pause`]
/// after each.
pub async fn each_with_pauses<T>(count: u32, item: impl Fn(u32) -> T) -> Vec<T> {
    let mut results = Vec::with_capacity(count as usize);
    for i in 0..count {
        results.push(item(i));
        pause().await;
    }
    results
}

/// Runs `first` and then `second`, and returns both results.
pub async fn both_with_pauses<A, B>(
    first: impl FnOnce() -> A,
    second: impl Future<Output = B>,
) -> (A, B) {
    let first = first();
    pause().await;
    (first, second.await)
}

/// Lets the page draw and respond, if it has not done so for a while. If the work is dropped
/// meanwhile, it stops here.
pub async fn pause() {
    thread_local! {
        static LAST: Cell<Instant> = Cell::new(Instant::now());
    }
    if LAST.get().elapsed() < HELD_UP {
        return;
    }
    // This uses a timer, because a page in the background does not draw any frames to wait for.
    let turn = Promise::new(&mut |resolve, _| {
        if let Some(window) = web_sys::window() {
            _ = window.set_timeout_with_callback(&resolve);
        }
    });
    _ = JsFuture::from(turn).await;
    LAST.set(Instant::now());
}

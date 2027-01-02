//! Does the same as `threads.rs` in a browser. There, the work runs on the page's own thread, so the
//! page can only draw and respond when the work pauses.

use std::{cell::Cell, time::Duration};

use js_sys::Promise;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;
use web_sys::MessageChannel;
use web_time::Instant;

/// How long the page may go without drawing. Shorter would look smoother, but each pause takes time.
const HELD_UP: Duration = Duration::from_millis(30);

/// How many threads can work at the same time, which is one.
pub fn threads() -> u32 {
    1
}

/// Runs `first` and then `second`, and returns both results.
pub fn both<A, B>(first: impl FnOnce() -> A, second: impl FnOnce() -> B) -> (A, B) {
    (first(), second())
}

/// Calls `item` for each number below `count`, and returns the results in order.
pub fn each<T>(count: u32, item: impl Fn(u32) -> T) -> Vec<T> {
    (0..count).map(item).collect()
}

/// The same as [`each`], which can [`pause`] after each call.
pub async fn each_with_pauses<T>(count: u32, item: impl Fn(u32) -> T) -> Vec<T> {
    let mut results = Vec::with_capacity(count as usize);
    for i in 0..count {
        results.push(item(i));
        pause().await;
    }
    results
}

/// The same as [`both`], which can [`pause`] between the two.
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
    // If the page cannot have a turn, the work goes on without one, and still gets done.
    _ = give_page_a_turn().await;
    LAST.set(Instant::now());
}

/// Waits for a message that the work sends to itself. The page handles whatever else is waiting
/// first.
///
/// A timer would do this as well. But browsers run the timers of a tab in the background only once a
/// second or less, and an export would take minutes there.
async fn give_page_a_turn() -> Result<(), JsValue> {
    let channel = MessageChannel::new()?;
    let (to, from) = (channel.port1(), channel.port2());
    let arrived = Promise::new(&mut |resolve, _| to.set_onmessage(Some(&resolve)));
    from.post_message(&JsValue::NULL)?;
    JsFuture::from(arrived).await?;
    to.close();
    Ok(())
}

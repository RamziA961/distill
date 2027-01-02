//! Shares work between threads.
//!
//! In a browser there are no threads to use, so there the work is done one part after another. Work
//! that takes long would then keep the page from drawing. So there are also functions that pause now
//! and then in a browser. Work that uses them is the same code everywhere.

#[cfg(target_family = "wasm")]
mod page;
#[cfg(not(target_family = "wasm"))]
mod threads;

// Both modules have the same functions.
#[cfg(target_family = "wasm")]
pub use page::*;
#[cfg(not(target_family = "wasm"))]
pub use threads::*;

#[cfg(test)]
mod tests {
    use std::{cell::Cell, pin::pin};

    use futures_lite::future::{block_on, poll_once};

    use super::*;

    #[test]
    fn work_shared_between_threads_is_given_in_order() {
        assert_eq!(both(|| 1, || "two"), (1, "two"));
        assert_eq!(
            block_on(both_with_pauses(|| 1, async { "two" })),
            (1, "two")
        );
        for count in [0, 1, 1000] {
            let doubled: Vec<_> = (0..count).map(|i| i * 2).collect();
            assert_eq!(each(count, |i| i * 2), doubled);
            assert_eq!(block_on(each_with_pauses(count, |i| i * 2)), doubled);
        }
    }

    /// Someone who leaves a view, for example, does not wait for the work that was going on there.
    #[test]
    fn work_that_is_dropped_stops_at_a_pause() {
        let done = Cell::new(0);
        {
            let work = pin!(async {
                for _ in 0..3 {
                    done.set(done.get() + 1);
                    pause().await;
                }
            });
            assert!(block_on(poll_once(work)).is_none());
        }
        assert_eq!(done.get(), 1);
    }
}

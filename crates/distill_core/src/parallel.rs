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

/// Whether threads can be started.
const THREADS: bool = !cfg!(target_family = "wasm");

/// How many threads can work at the same time. In a browser, this is one.
pub fn threads() -> u32 {
    if !THREADS {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, |threads| threads.get() as u32)
}

/// Runs `first` and `second` at the same time, and returns both results. In a browser, it runs one
/// after the other.
pub fn both<A, B: Send>(first: impl FnOnce() -> A, second: impl FnOnce() -> B + Send) -> (A, B) {
    if !THREADS {
        return (first(), second());
    }
    std::thread::scope(|scope| {
        let second = scope.spawn(second);
        let first = first();
        (first, second.join().expect("the work does not panic"))
    })
}

/// Calls `item` for each number below `count`, spread over all the CPU's threads, and returns the
/// results in order. In a browser, it calls them one after another.
pub fn each<T: Send>(count: u32, item: impl Fn(u32) -> T + Sync) -> Vec<T> {
    if !THREADS {
        return (0..count).map(item).collect();
    }
    let per_thread = count.div_ceil(threads()).max(1);
    std::thread::scope(|scope| {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_shared_between_threads_is_given_in_order() {
        assert_eq!(both(|| 1, || "two"), (1, "two"));
        for count in [0, 1, 1000] {
            assert_eq!(
                each(count, |i| i * 2),
                Vec::from_iter((0..count).map(|i| i * 2))
            );
        }
    }
}

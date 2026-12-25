//! Sharing work between threads where there are any: a browser offers none, and there the
//! work is done in turn.

/// Whether threads can be started.
const THREADS: bool = !cfg!(target_family = "wasm");

/// What `first` and `second` give, worked out side by side.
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

/// What `item` gives for each number under `count`, in order, worked out on every thread the
/// CPU offers.
pub fn each<T: Send>(count: u32, item: impl Fn(u32) -> T + Sync) -> Vec<T> {
    if !THREADS {
        return (0..count).map(item).collect();
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
    let per_thread = count.div_ceil(threads).max(1);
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

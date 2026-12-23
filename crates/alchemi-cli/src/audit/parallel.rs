//! Bound concurrent syntax trees. Inputs stay borrowed and results stay in order.
use std::{
    panic::resume_unwind,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

const MAX_WORKERS: usize = 4;
const FILES_PER_WORKER: usize = 32;
/// Only the calling thread reads larger files, so one such tree exists at a time.
const LARGE: usize = 256 * 1024;

fn workers(files: usize) -> usize {
    let available = thread::available_parallelism().map_or(1, usize::from);
    (files / FILES_PER_WORKER).min(available).min(MAX_WORKERS)
}

/// One result per file, in the order of the input. Each thread starts with its
/// own `state` and takes a few files at a time, so a slow folder is shared.
/// Never publish partial results when a worker panics.
pub(super) fn each<T: Sync, S, R: Send>(
    files: &[T],
    bytes: impl Fn(&T) -> usize,
    state: impl Fn() -> S + Sync,
    inspect: impl Fn(&mut S, &T) -> R + Sync,
) -> Vec<R> {
    share(files, workers(files.len()), bytes, state, inspect)
}

pub(super) fn share<T: Sync, S, R: Send>(
    files: &[T],
    workers: usize,
    bytes: impl Fn(&T) -> usize,
    state: impl Fn() -> S + Sync,
    inspect: impl Fn(&mut S, &T) -> R + Sync,
) -> Vec<R> {
    if workers < 2 {
        let mut state = state();
        return files.iter().map(|file| inspect(&mut state, file)).collect();
    }
    let (large, small): (Vec<_>, Vec<_>) =
        (0..files.len()).partition(|&n| bytes(&files[n]) > LARGE);
    let next = AtomicUsize::new(0);
    let work = |first: &[usize]| {
        let mut state = state();
        let mut done = Vec::new();
        let mut chunk = first;
        loop {
            done.extend(chunk.iter().map(|&n| (n, inspect(&mut state, &files[n]))));
            let start = next.fetch_add(FILES_PER_WORKER, Ordering::Relaxed);
            if start >= small.len() {
                return done;
            }
            chunk = &small[start..small.len().min(start + FILES_PER_WORKER)];
        }
    };
    let mut done = thread::scope(|scope| {
        // Without another thread the caller simply does more of the work.
        let others: Vec<_> = (1..workers)
            .filter_map(|_| {
                thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || work(&[]))
                    .ok()
            })
            .collect();
        let mut done = work(&large);
        for worker in others {
            done.extend(worker.join().unwrap_or_else(|e| resume_unwind(e)));
        }
        done
    });
    done.sort_unstable_by_key(|(n, _)| *n);
    done.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Barrier, Mutex};

    #[test]
    fn few_files_stay_on_one_thread() {
        assert_eq!([0, 1, 31].map(workers), [0; 3]);
        assert!(workers(63) < 2);
        assert!((1..=MAX_WORKERS).contains(&workers(100_000)));
    }

    #[test]
    fn every_file_gives_one_result_in_order_for_any_number_of_threads() {
        for count in [0, 1, 31, 32, 33, 200] {
            let files: Vec<_> = (0..count).collect();
            for workers in 0..=5 {
                let size = |n: &usize| {
                    if n.is_multiple_of(7) {
                        LARGE + 1
                    } else {
                        LARGE
                    }
                };
                let result = share(&files, workers, size, || 0, |_, n| n * 2);
                assert!(result.into_iter().eq(files.iter().map(|n| n * 2)));
            }
        }
    }

    /// Two threads that wait for each other at their first file.
    fn together<T: Sync>(files: &[T], bytes: impl Fn(&T) -> usize, inspect: impl Fn(&T) + Sync) {
        let both = Barrier::new(2);
        let first = |started: &mut bool, file: &T| {
            if !std::mem::replace(started, true) {
                both.wait();
            }
            inspect(file);
        };
        share(files, 2, bytes, || false, first);
    }

    #[test]
    fn the_caller_reads_large_files_while_others_continue() {
        let files: Vec<_> = (0..64).map(|n| if n < 3 { LARGE + 1 } else { 1 }).collect();
        let threads = Mutex::new(vec![]);
        together(
            &files,
            |bytes| *bytes,
            |bytes| {
                if *bytes > LARGE {
                    threads.lock().unwrap().push(thread::current().id());
                }
            },
        );
        assert_eq!(*threads.lock().unwrap(), [thread::current().id(); 3]);
    }

    #[test]
    #[should_panic(expected = "incomplete review")]
    fn worker_failure_never_returns_a_partial_review() {
        let caller = thread::current().id();
        together(
            &[(); 200],
            |_| 1,
            |_| assert!(thread::current().id() == caller, "incomplete review"),
        );
    }
}

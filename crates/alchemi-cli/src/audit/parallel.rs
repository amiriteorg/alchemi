//! Bound concurrent syntax trees. Inputs stay borrowed and outputs stay in path order.
use std::thread;

const MAX_WORKERS: usize = 4;
const FILES_PER_WORKER: usize = 32;

pub(super) fn workers(mut sizes: impl ExactSizeIterator<Item = usize>) -> usize {
    let count = sizes.len() / FILES_PER_WORKER;
    if count < 2 || sizes.any(|bytes| bytes > 256 * 1024) {
        return 1;
    }
    let available = thread::available_parallelism().map_or(1, usize::from);
    count.min(available).min(MAX_WORKERS)
}

// Run one range on the caller. A refused spawn falls back to the caller too.
// Never publish partial results when a worker panics.
pub(super) fn ordered<T: Sync, R: Send>(
    files: &[T],
    workers: usize,
    inspect: impl Fn(&[T]) -> R + Sync,
) -> Vec<R> {
    if workers == 1 || files.is_empty() {
        return vec![inspect(files)];
    }
    thread::scope(|scope| {
        let mut chunks = files.chunks(files.len().div_ceil(workers));
        let first = chunks.next().unwrap();
        let pending: Vec<_> = chunks
            .map(|chunk| {
                let handle = thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || inspect(chunk));
                (chunk, handle)
            })
            .collect();
        let mut results = vec![inspect(first)];
        for (chunk, handle) in pending {
            results.push(match handle {
                Ok(worker) => worker
                    .join()
                    .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                Err(_) => inspect(chunk),
            });
        }
        results
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_and_large_input_guards() {
        let path = "src/index.js".to_string();
        let tiny = "export const x=1;".to_string();
        let large = " ".repeat(256 * 1024 + 1);
        let mut files = vec![(&path, &tiny); 63];
        assert_eq!(workers(files.iter().map(|(_, text)| text.len())), 1);
        files.resize(150, (&path, &tiny));
        assert!((1..=4).contains(&workers(files.iter().map(|(_, text)| text.len()))));
        files.push((&path, &large));
        assert_eq!(workers(files.iter().map(|(_, text)| text.len())), 1);
    }

    #[test]
    #[should_panic(expected = "incomplete range")]
    fn worker_failure_never_returns_a_partial_review() {
        ordered(&[0, 1], 2, |slice| {
            assert_eq!(slice[0], 0, "incomplete range")
        });
    }
}

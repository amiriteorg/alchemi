//! Bound concurrent syntax trees. Inputs stay borrowed and outputs stay in path order.
use std::thread;

const MAX_WORKERS: usize = 4;
const FILES_PER_WORKER: usize = 32;

pub(super) fn workers(files: &[(&String, &String)]) -> usize {
    let count = files.len() / FILES_PER_WORKER;
    if count < 2 || files.iter().any(|(_, text)| text.len() > 256 * 1024) {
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
    use crate::audit::{Budgets, Config, Files, change::Missing, review_chunk};

    #[test]
    fn small_and_large_input_guards() {
        let path = "src/index.js".to_string();
        let tiny = "export const x=1;".to_string();
        let large = " ".repeat(256 * 1024 + 1);
        let mut files = vec![(&path, &tiny); 63];
        assert_eq!(workers(&files), 1);
        files.resize(150, (&path, &tiny));
        assert!((1..=4).contains(&workers(&files)));
        files.push((&path, &large));
        assert_eq!(workers(&files), 1);
    }

    #[test]
    fn mixed_language_ranges_match_one_parser_including_errors_and_duplicate_imports() {
        let files = Files::from([
            (
                "a.ts".into(),
                "import './z'; import './lost';\nimport './lost';".into(),
            ),
            ("b.py".into(), "from gone import x\n".into()),
            ("bad.ts".into(), "export const =".into()),
            ("c.test.ts".into(), "test.only('x',()=>{});".into()),
            ("d.rs".into(), "mod sibling;".into()),
            ("e.py".into(), "def invalid(:".into()),
            ("f.ts".into(), "import './missing';".into()),
            ("z.ts".into(), "export const y=1;".into()),
            ("z2.ts".into(), "debugger;".into()),
        ]);
        let build = alchemi_graph::build::Build::from_sources(&files).unwrap();
        let known = files.keys().cloned().collect();
        let pairs = files.iter().collect::<Vec<_>>();
        let inspect = |count| {
            let batches = ordered(&pairs, count, |chunk| {
                review_chunk(
                    chunk,
                    &Config::default(),
                    &Budgets::default(),
                    true,
                    &known,
                    Some(&build),
                )
            });
            let mut modules = vec![];
            let mut issues = vec![];
            let mut missing = Missing::default();
            for (part, warnings, gaps) in batches {
                modules.extend(part);
                issues.extend(warnings);
                missing.merge(gaps);
            }
            assert_eq!(modules[0].imports, ["z.ts"]);
            assert_eq!(
                issues.iter().filter(|i| i.rule == "syntax.parse").count(),
                2
            );
            assert!(
                issues
                    .iter()
                    .any(|i| i.rule == "alchemi.quality.focused-test")
            );
            (serde_json::to_vec(&(modules, issues)).unwrap(), missing)
        };
        let single = inspect(1);
        for n in 2..=4 {
            assert_eq!(single, inspect(n));
        }
    }

    #[test]
    #[should_panic(expected = "incomplete range")]
    fn worker_failure_never_returns_a_partial_review() {
        ordered(&[0, 1], 2, |slice| {
            assert_eq!(slice[0], 0, "incomplete range")
        });
    }
}

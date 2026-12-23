# ADR 0222 — Bounded parallel source review

A small change still requires both source inventories. Unchanged
callers can lose dependencies, build configuration can redirect imports
and syntax gaps must remain visible. In a generated 1,500-file Git review,
timing the base and candidate review passes together took about 1.11 s.
Loading both Git snapshots took 112–169 ms in the same three trials.

## Decision

Share the immutable build, known paths, configuration and source strings
within a single snapshot. Split the sorted paths into contiguous ranges
and review each with independent web, Rust and Python parsers. Keep one
range on the calling thread. At most three additional scoped threads run,
with eight MiB of stack each. Cap concurrency by available parallelism
and one worker per 32 entries. Use one worker for fewer than 64 entries,
when parallelism is unknown, or if any input exceeds 256 KiB. These
conservative cutoffs limit simultaneous parser memory. They do not change
file admission limits. [ADR 0234](0234-large-files.md) later replaced the
fixed ranges and applies the size cutoff to each file.

Join in input order. Each path belongs to one worker, so unresolved
import sites remain in source order within each importer. Build the
graph after combining all modules. Emit disabled rules and test reach
diagnostics once. If thread creation fails, process that range on the
caller. Propagate worker panics and withhold the result.

Parallelizing just the two revisions would give a single inventory no
benefit. Persistent result caching requires separate invalidation for
rules, metadata, relinking and syntax changes. This approach adds no
dependencies, on-disk state, execution permissions or CLI flags. It
spends more CPU concurrently and can increase peak memory. A single
expensive range can still dominate latency.

## Verification and rollback

Run the parallel unit tests and CLI review, audit, MCP, GitHub review,
CI, organization and full suites. Check duplicate import sites, cross-range
reachability, invalid inputs, deterministic ordering and worker failure.
Revert this change to restore serial processing. No report migration is
needed.

## Local measurement

Compare the release CLI from `4d516f7` with this change on the same
host. Use a copy of the baseline binary outside the build directory.

```sh
cargo build --locked --release --workspace
python3 -IB tools/benchmark_review.py /path/to/baseline target/release/alchemi
python3 -IB tools/benchmark_review.py /path/to/baseline target/release/alchemi --groups 10
```

The benchmark creates a packed Git repository with TypeScript, Python
and TypeScript test files. One test file changes to a focused test. Time
covers a fresh CLI process, local Git reads, both reviews and JSON
output. No project code runs. Every trial must report the focused test,
exit 1 and match the original JSON byte for byte. One warm-up per
binary precedes 21 paired trials with randomized order.

On Apple M5 Pro, macOS 27.2.1, Rust 1.99.1, Apple Git 2.54.0, with
no competing builds during the recorded trials:

| Files and raw measurements | Median ms before / after | p95 ms before / after | Peak MiB before / after |
| --- | ---: | ---: | ---: |
| [1,500](../benchmarks/review-1500.json) | 1,439 / 638 | 1,538 / 723 | 15.16 / 15.97 |
| [30](../benchmarks/review-30.json) | 245 / 259 | 320 / 305 | 8.23 / 8.19 |

The large case saved a median 782 ms per pair. Its 95% bootstrap
interval was 756–869 ms. The small serial case was inconclusive
(−27 to +27 ms). Intervals resample paired differences with replacement
10,000 times using Python random seed 220. The p95 is the nearest-rank
observation. Results describe these generated inputs on one machine.
Network acquisition, installation, sandbox execution and hosted CI
latency are outside the measurement.

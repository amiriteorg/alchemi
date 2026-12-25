# ADR 0223 — Parse unchanged files once per review

A one-file edit in the 1,500-file benchmark from [ADR 0222](0222-parallel-review.md)
previously required two passes over the same 1,499 unchanged files.
Sampling the release CLI on a 7,500-file variant
showed the worker stacks spending most of their time in source review,
including tree-sitter parsing and rule evaluation.

## Decision

Walk the sorted union of paths within the same worker limits. Check the
larger input on each path for the serial fallback. Share the observations
from one path only if its parser inputs match byte for byte, under the
same language selection, base policy and budgets. Keep raw import names
and lines local to the worker until both sides have resolved them.
Copy file diagnostics, including parse failures, to both inventories.
Drop observations before the next path. Never retain parser results on
disk or across requests.

Web import collection consults npm workspace declarations. Take the
independent path if any package.json changes, the caller supplies a
separate workspace, or one inventory is empty. Continue to process
single-snapshot audits and nightly inventories independently.

[ADR 0235](0235-read-the-base-once.md) later replaced this walk. The facts
of a file now last for one gate run, and every import is linked again in each
snapshot. A changed `package.json` needs no separate path anymore.
[ADR 0236](0236-base-server.md) lets one process keep the facts of a base for
several runs, in memory only.

Rebuild each graph using its own paths and build metadata. A deleted
module, a new import target or a compiler mapping can change the impact
of an untouched caller. Resolve each occurrence before deduplicating
edges. Compute test reach only after joining all workers. Local rules,
change analysis, digests and sandbox checks remain independent. Static
results still leave behavior unverified.

Reusing a linked module would miss changes to resolution. A persistent
cache would also need versioning, eviction and privacy controls. The
tradeoff here is a sorted path index with borrowed inputs and keeping
both sets of outputs until the workers finish. Reviews with little shared
source may gain nothing.

## Verification and rollback

Run the CLI audit unit tests, including the independent comparison oracle,
and the review integration test for an unchanged import newly linked by a
workspace manifest. Run `make check-review check-audit check-mcp check-ci
check-github-review check-github-org` with the fixture images and the full
profile. Revert this PR to restore separate passes. There is no state to
migrate or invalidate.

## Local measurement

Compare the release CLI built from `b7e0dd3` with this revision on the
same machine. Copy the first binary outside the target directory before
building the second. Use both commands from ADR 0222.

```sh
cargo build --locked --release --workspace
python3 -IB tools/benchmark_review.py /path/to/baseline target/release/alchemi
python3 -IB tools/benchmark_review.py /path/to/baseline target/release/alchemi --groups 10
```

On Apple M5 Pro, macOS 27.2.1, Rust 1.99.1 and Apple Git 2.54.0, we ran
21 pairs in randomized order following a warm-up. Each run reviewed a
one-test change in a generated TypeScript and Python Git repository.
Every JSON report matched the baseline byte for byte, including the
blocking focused test and unverified behavior.

| Files and samples | Median ms before / after | p95 ms before / after | Peak MiB before / after |
| --- | ---: | ---: | ---: |
| [1,500](../benchmarks/paired-1500.json) | 679 / 508 | 730 / 568 | 15.97 / 16.59 |
| [30](../benchmarks/paired-30.json) | 243 / 223 | 273 / 298 | 8.36 / 8.50 |

The larger review cleared the 15% reduction target with a 25% lower
median. The median paired saving was 179 ms (95% bootstrap interval
151–198 ms). Small reviews were inconclusive (−12 to +27 ms) and had
a higher observed p95. The intervals use 10,000 resamples of the 21
paired differences with replacement, Python random seed 223 per case
and nearest-rank percentiles. Network, sandbox and CI time are outside
this measurement.

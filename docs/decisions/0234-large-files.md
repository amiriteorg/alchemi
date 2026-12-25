# ADR 0234 — One large file no longer stops a parallel review

[ADR 0222](0222-parallel-review.md) used one thread for the whole review as
soon as any input exceeded 256 KiB. That kept memory low, because a syntax
tree is many times larger than its source. Most monorepos contain such a
file, often a generated one, so the largest projects got no parallel review
at all.

## Decision

Keep the bound on memory and apply it to the file instead of the review.
The calling thread reads every file over 256 KiB and joins the others
afterwards, so at most one such tree exists at a time. Up to three more
threads read the smaller files.

Threads take 32 files at a time instead of one fixed range each. A folder
of slow files no longer holds up one range while the other threads wait.
Results return to the order of the input before anything is linked. When a
thread cannot start, the others do its work. A panic still withholds the
whole result.

At most four threads run, with 32 files for each, and fewer than 64 files stay
on one thread. Those limits and all file limits are unchanged. Reports are the
same byte for byte.

## Limits

A review with several files close to 2 MiB can still spend most of its time
on the calling thread. Peak memory can grow by three trees of files up to
256 KiB. More threads would shorten the review of the largest projects and
need another look at memory first.

## Verification and rollback

Run the parallel and syntax unit tests and the ADR 0222 suites. The tests
cover order for any number of threads, large files on the calling thread
while others continue, and a failing thread. Revert this change to restore
the old rule. There is no state to migrate.

## Local measurement

The [paired benchmark](0223-paired-syntax.md) now has `--large`, which adds
one file of about 400 KiB.

```sh
python3 -IB tools/benchmark_review.py /path/to/baseline target/release/alchemi --large
```

On an Apple M5 Pro with macOS 27.2.1, 21 pairs in random order after a warm-up,
with identical reports:

| Input and samples | Median ms before / after | p95 ms before / after | Peak MiB before / after |
| --- | ---: | ---: | ---: |
| [1,501 files, one large](../benchmarks/large-file-1501.json) | 554 / 288 | 584 / 305 | 34.56 / 36.11 |
| 3,000 files, none large | 430 / 430 | 449 / 446 | 23.31 / 25.03 |
| 30 files, none large | 123 / 122 | 132 / 132 | 8.50 / 8.55 |

One `alchemi gate` run over a TypeScript monorepo of 9,462 files took a median
of 4.3 seconds instead of 11.7 (three runs each) with the same decision. Its
peak memory went from 301 to 310 MB.

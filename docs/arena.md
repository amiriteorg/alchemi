# Arena · 0.1.0 development benchmarks

**Alchemi found 25 of 26 focused Jest test sites.** The
[previous run](https://github.com/amiriteorg/alchemi/blob/669c23c4a0ceaf52513d3bdf5285fda88f4ffca7/docs/arena-jest.json)
found four on the same corpus. The scanner now recognizes bracket access,
parameterized tests, focused shorthands and explicit Jest aliases. The
remaining miss is `context.only()` with a custom alias configured outside
the [source snippet](../fixtures/arena/jest/cases.json).

## Static review

| Corpus | Lines | Matched | Missed | Extra | FP/KLoC | p50 (µs) | p95 (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Jest focus](arena-jest.json) | 54 | 25 | 1 | 0 | 0 | 267 | 289 |
| [Web](arena.json) | 43 | 13 | 0 | 0 | 0 | 174 | 398 |
| [Specialists](arena.json) | 88 | 8 | 0 | 0 | 0 | 256 | 351 |
| [Rust tests](arena-rust.json) | 90 | 5 | 0 | 0 | 0 | 212 | 225 |

Each link opens the raw measurements. Matched means the rule, file and
starting line agreed with a label. Each label can match once. Extra reports
count as false positives. FP/KLoC scales those extras to 1,000 lines.
The small samples limit what zero false positives can tell us about other
projects.

Each reference run used a release build on macOS and Apple silicon with
18 available threads. The median and 95th percentile cover 21 timed passes
over the **whole corpus** after one warm-up. They include parsing and
analysis in memory. Startup, disk I/O, fixture decoding and writing JSON are
outside the timer. These separate runs are regression baselines. Compare
only the same corpus ID and comparable environments.

### Where the Jest labels come from

The [upstream focused-test suite](https://github.com/jest-community/eslint-plugin-jest/blob/0206a8aaa1f8bc31a5bec051cb6c51d043637566/src/rules/__tests__/no-focused-tests.test.ts)
from eslint-plugin-jest 29.0.1 provides 14 valid snippets and 25 invalid
snippets. One has two errors. Alchemi scored all 39, including a repeated
example and a global alias with no binding in the snippet. It reads syntax
without loading Jest settings or running tests. The unresolved alias counts
against recall. The other three corpora use Alchemi's own labels. Their
results are kept separate. [ADR 0212](decisions/0212-focused-tests.md)
records the additional time spent recognizing focused calls.

A separate [CLI regression test](../crates/alchemi-cli/tests/scan.rs)
scans the same 39 files twice. The default scan matches 25 sites.
[Declaring `context` as `describe`](../README.md#declare-jest-global-aliases)
matches all 26. Neither scan produces extra findings. Only the default
run contributes to the table above. Reproduce the comparison with
`cargo test --locked -p alchemi-cli --test scan jest_globals_replay`.

## Verified repairs

All three [seeded fixes](arena.json) passed project tests and extra examples
withheld from generation. A deliberately overfitted shipping fix passed the
visible case and failed the extra case. The repair report records image
IDs, baseline and patch IDs, proposal counts and wall time including guest
startup. These public fixtures cannot establish a fix rate on unseen repos.

## Reproduce

From the repository root with the pinned Rust toolchain, run each command
separately. The Jest command currently exits **1** and prints the differences.
Exit **2** means the measurement could not be completed.

```sh
make build
target/release/alchemi arena run --observations
target/release/alchemi arena run --specialists --observations
target/release/alchemi arena run --rust --observations
target/release/alchemi arena run --jest --observations
```

The [repair benchmark](../README.md#benchmark-verified-repairs) also needs
local Node and Python images and a Docker socket. See
[ADR 0211](decisions/0211-independent-arena.md) for corpus provenance,
the release refresh procedure and regression checks.

# Arena · 0.1.0 development benchmarks

**Alchemi found 4 of 26 focused Jest test sites.** It caught direct calls
like `test.only()`. It missed bracket access, parameterized suites, focused
shorthands and aliases. The [Jest cases](../fixtures/arena/jest/cases.json)
show exactly which patterns to check by hand before trusting a passing suite.

## Static review

| Corpus | Lines | Matched | Missed | Extra | FP/KLoC | p50 (µs) | p95 (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Jest focus](arena-jest.json) | 54 | 4 | 22 | 0 | 0 | 342 | 503 |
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
example and a configured alias that Alchemi cannot resolve. It reads syntax
without loading Jest settings or running tests. The 22 misses count against
recall even when the upstream rule has a wider scope. The other three
corpora use Alchemi's own labels. Their results are kept separate.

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

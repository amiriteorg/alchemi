# 0010 · Check function results and cost as input grows

## Context

A function can be correct and fast on every small acceptance example while
slowing dramatically on real inputs. An absolute time budget on one call
depends heavily on the host. A growth ratio alone rewards making small inputs
slower. We want reviewers to see the evidence for both correctness and cost.

## Decision

Use an optional [workload description](../../README.md#check-performance-as-input-grows)
in the existing v1 function case. Keep the seed example and its optional median
budget. The CLI creates bounded inputs locally. Expanding a repeated seed is
limited to 1 MiB by a conservative whole-cycle estimate. The container receives
the source snapshot, generated arguments, call order and function selector.
The expected answers and budgets stay in the CLI. The same runner, output limits
and execution deadlines apply. No new dependencies or host commands are needed.

For each of two fresh containers, rotate the three sizes every round and reverse
the level order in the second container. Each size occupies each position seven
times after warm-up. Call with a fresh deep copy, time the function including
awaits, then encode the answer. Exclude input generation, copying arguments,
module import and process startup. Shared module state, caches, JIT compilation,
allocation and scheduling can still affect results. Use deterministic functions
with small JSON answers. Large replies can exhaust the output limit.

- Check all three warm-ups and 21 measured results per size locally. Stop on a
  wrong result, report the failing sizes and discard that run's timings. A call
  failure is distinct from a wrong answer. Missing or malformed measurements
  leave the check unverified. Only observed output mismatches can witness
  behavior missed by passing tests in a mutation challenge.
- Keep all measured times in chronological order for each size. For 21 sorted
  samples use the 11th as median and 20th as nearest-rank p95. Report median
  absolute deviation (MAD). Divide each large time by the greater of 0.1 ms
  and that round's small time. Summarize the 21 ratios the same way. The floor
  reduces timer noise and can hide growth on very short calls.
- Use the 6th and 16th sorted observations as a band around the median. Under
  independent continuous sampling this would have about 97.34% coverage by
  the binomial sign test. These calls may be correlated. Treat the band as a
  noise indicator. It cannot establish algorithmic complexity or predict
  production latency.
- Fail growth when both lower bounds exceed the limit. Fail tail latency when
  both large p95s exceed the limit. Pass only if both upper bounds and both
  p95s meet every configured limit. Otherwise leave timing unverified. The
  middle workload helps reviewers spot discontinuities and must also produce
  the correct answer.

Expose the measurements in CLI and offline reports. MCP checks the reported
statistics against the samples and binds the budgets to the last observed
workloads. A repair must pass the complete contract twice. For an original
growth failure the upper end of every candidate's largest-size median band
must fall below the lower end of both original bands. The same rules apply
to submitted diffs and automatic repairs.

The JavaScript and TypeScript adapter can propose a single-pass distinct count
for a specific same-array filter and indexOf expression. For 6,000 distinct
IDs, scanning prefixes of length 1 through 6,000 requires 18,003,000 element
comparisons. A Set trades storage for faster lookup. Sparse arrays, NaN and
custom methods may behave differently. The negative integration test exercises
a difference that appears only on larger inputs and requires empty patch output.
A clean audit covers the specified examples only. As with all local execution,
a hostile implementation could tamper with in-process measurements.

## Reproduce the catalog comparison

Use an optimized build, the [Node sandbox](../../README.md#run-examples) and
the unmodified [fixture](../../fixtures/audit-catalog). Run sequentially.

```sh
make build
catalog_repair() {
  ./target/release/alchemi repair fixtures/audit-catalog \
    --docker-socket "$ALCHEMI_DOCKER_SOCKET" --sandbox-image "$ALCHEMI_SANDBOX_IMAGE" "$@"
}
catalog_repair --format patch > target/catalog-fix.patch
for n in 1 2 3 4 5; do
  catalog_repair --patch target/catalog-fix.patch --format json > "target/catalog-$n.json" || break
done
```

One local sample used Apple M5 Pro, macOS 27.2.1 arm64, Rust 1.99.1 and
Node 24.24.0 in Docker Desktop with image ID
`sha256:0b019592717d952c939500c73f855a8441f7b6d0b9ad4b4cdcaf086c7de477c4`.
All five submitted repairs verified. Each row summarizes ten fresh containers
(two per repetition) by the median of each reported statistic. Times are in
milliseconds at 6,000 IDs. Growth compares 1,500 to 6,000 IDs.

| Stage | Median | Range of medians | p95 | MAD | Growth |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original | 5.8142 | 5.7390–5.8569 | 6.0181 | 0.0355 | 15.28× |
| Candidate | 0.1099 | 0.0992–0.1250 | 0.1775 | 0.0053 | 1.10× |
| Confirmation | 0.1167 | 0.1032–0.1232 | 0.1779 | 0.0061 | 1.17× |

Across all runs, the original median bands lay between 5.717 and 6.090 ms.
Every candidate and confirmation band lay between 0.095 and 0.154 ms.
The median of the 20 optimized medians was about 50.5 times faster than
the median of the ten original medians. These figures describe this fixture
on this machine. Raw samples are in the generated `target/catalog-*.json`
files under each run's `scaling["CATALOG case 1"].runs`.

The fixture limits growth to 8× and p95 to 8 ms. Its small optimized calls
often hit the denominator floor. Recalibrate budgets on the target hardware.

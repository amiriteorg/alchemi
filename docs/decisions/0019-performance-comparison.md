# 0019. Compare verified workloads between project snapshots

Accepted

## Context

A generated rewrite can return all the right answers and fit a generous performance budget while making its most common operation slower. The [catalog reference](../../fixtures/catalog-reference) and [rewrite](../../fixtures/audit-catalog) illustrate this. Comparing two archived audit reports would also compare different environments, load and possibly different inputs.

## Decision

Opt into timing with `compare --performance` or the MCP launch option `--compare-performance`. Keep the output-only version 1 contract unchanged by default. Require at least one [scaling workload](0010-workload-scaling.md). Reject `--format spec` in this mode. Operators can still export changed acceptance examples separately.

Use the [ordinary behavior comparison](0015-behavior-comparison.md) first. A changed or inconclusive sample prevents all timing runs. Use the same reviewed contract and image for both projects. Keep the two source snapshots separate and recheck them at the end. Each scaling workload uses four disposable containers in reference, candidate, candidate, reference order. Both implementations receive the same balanced size schedule within each pass. The host checks every answer including warmups. A missing reply, failed call or incorrect scaled answer makes the comparison incomplete and suppresses all trend labels. Keep inputs, outputs and project source out of the report.

For each size, take the sixth and sixteenth of 21 sorted call times after three warmups. Combine passes using the lower of the two lower bounds and the higher of the two upper bounds. The slower side's lower bound must exceed the faster side's upper bound by more than 25% and more than 0.5 ms. The absolute margin limits sensitivity to very short calls. These thresholds screen for changes. Choose separate budgets for production objectives. Identical snapshot IDs with an apparent speed difference give an unclear result. A candidate is within tolerance when its upper bound rules out a material slowdown and a speedup has not been established. If a slowdown remains possible, repeat on an idle machine.

Keep the output counts independent from the performance decision. For complete workloads, a confirmed slowdown has priority, then a confirmed candidate scaling budget breach, then unresolved uncertainty. Both kinds of confirmed failures exit 1. Unresolved uncertainty exits 2. A passing candidate may improve on a reference that missed a budget. A comparison covers the contract's scaling budgets only. Other audit gates, including seed time limits and project tests, remain separate.

The server requires the latest passing audit, matches the workload configuration and trial positions to it, and independently recomputes statistics and trends. Omit the opt-in flag on both interfaces to return to output-only reports.

## Limits and verification

The intervals describe sample dispersion under repeated calls in one process. Samples can be correlated. The check excludes module load, process startup, argument copying and JSON transport. It cannot prove the algorithm's complexity or extrapolate to production traffic. Runtime measurements come from the sandbox process and assume cooperative code. Profile a flagged workload before attributing the slowdown to a particular implementation detail.

Use the [reproduction commands](../../README.md#check-for-slowdowns-in-a-rewrite) and `make check-compare` on the same host. `make check-scaling` exercises the shared runner and repair checks. The regression tests cover order reversal, private data, a wrong warmup answer, absent workload data, altered samples and output-only compatibility.

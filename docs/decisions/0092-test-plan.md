# ADR 0092 — Choose candidate tests for several files

## Context

Calling `trace-tests` separately for every changed file repeats parsing
and can suggest the same test many times. An agent needs a starting list
and a way to see which files still lack a known test path.

## Decision

Add `test-plan` and the read-only MCP tool `alchemi_test_plan`. Reuse the
[trace snapshot, links and privacy rules](0086-test-paths.md). Accept
relative implementation or test files through repeated CLI `--focus` or
the MCP `paths` array. The CLI alone accepts `--head`. Never execute code,
read the persistent index or infer test collection.

Build outgoing edges once. Start a breadth-first traversal at all candidate
tests and save only the first predecessor per source. For equally short
paths prefer an explicitly requested test, then a test with more distinct
direct links to requested implementations, then lexical test path order.
Keep syntax order for remaining ties. Multiple edges, cycles and duplicate
references cannot inflate the traversal. This heuristic does not guarantee
a minimum set of tests or coverage of any behavior.

The v1 report includes `snapshotId`, optional `headCommit`, `behavior`
fixed to `unverified`, `tests` and `unlinked`. List each suggested test
once, with its `requested` flag and `paths` containing each assigned
`focus` and its line-numbered `steps`. Sort by descending assignment
count then test path. Preserve requested tests with zero assigned sources.
Every requested path appears exactly once as a requested test, a linked
source or an unlinked source. MCP validates the partition, continuity,
acyclicity, group counts and absence of execution claims.

## Limits and checks

Select 1–256 unique paths totaling at most 64 KiB, up to 4,096 bytes
each. Reject manifests, declarations, missing paths, invalid syntax,
unstable snapshots and plans exceeding 256 steps per assignment or
reaching 1 MiB of JSON. Buffer the response within that limit. Exit 2
without partial results on failure. Exit 0 for a valid selection even
when no links exist.

Run the trace suites, CLI `test_plan` tests and real MCP stdio tests.
Check order independence, shared links, cycles, shorter paths, committed
and working inputs, malformed reports and output bounds. Roll back by
removing the CLI command and MCP registration together. Existing single
file trace contracts stay unchanged and no stored state needs migration.

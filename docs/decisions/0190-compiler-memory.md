# ADR 0190 — Locate large compiler processes during Cargo checks

## Decision

A memory kill in a [Cargo check](0189-cargo-test-check.md) can occur
while checking a dependency. Reducing the number of parallel jobs may
have little effect if one process accounts for much of the guest budget.
Give the operator a lead for profiling while preserving the original
memory observation and unverified verdict.

Only the check guest samples cgroup v2 `memory.current` every half
second during Cargo execution. Inspect its own Linux process namespace
only when usage reaches 95% of the 6 GiB limit. This excludes many
earlier large processes that finished while memory was available.
A large dependency can finish even near the limit. Use only the
last four polls before the first observed kill or Cargo completion.
Look for a process named `rustc` with at least 3 GiB resident, half the 6 GiB limit. Match the first
`--crate-name` argument in a bounded command prefix. Keep all process
details inside the guest. Ignore incomplete reads, short-lived processes
and missing observations. Sampling does not change the outer deadline.

A failed check needs the existing paired cgroup counter increments.
With a single observed crate label, resolve hyphens as underscores
against Cargo.lock. Require exactly one match across all packages
and an external Git or registry source. Send just the zero-based package
index. Both guests must report a kill and the same index. The host
independently parses the pinned lockfile, validates the referenced
name and version, and rechecks source kind and name uniqueness.
Only then may the report include `largeCompilerCandidate` with that
name and version. Missing or conflicting attribution leaves the
memory and storage observations independent.

## Limits

Resident pages include shared memory. Sampling may miss peaks.
Crate labels may differ from package names. An alias, a build script
or another guest process can mislead this heuristic. There is no
claim about the victim, the cause, or a required budget. Inspect the
dependency's enabled features and profile a separate isolated build
before proposing changes. Never derive a repair or test pass from this
evidence.

## Compatibility and rollback

This optional v1 report field is absent from plans, successful checks
and old reports. Strict consumers should allow the field before
upgrading. Existing snapshot identities, test runners, scheduled jobs
and approvals are unchanged. Revert the CLI and embedded guest together
to stop sampling. Repeat the 0189 checks, including invalid package
records, ambiguous labels, independent memory evidence and privacy
checks. Validate repeated attribution on a real constrained build.

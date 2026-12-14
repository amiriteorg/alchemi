# ADR 0112 — Bound larger offline Cargo builds

## Context

A cold build of a Rust workspace can exhaust the 2 GiB guest before
libtest starts. A larger temporary directory alone does not provide
additional memory. Increasing limits automatically would allow a project
to consume more resources than the operator selected.

## Decision

Add an explicit Cargo-only `--large-build` selection to the [Rust
command](0110-rust-tests.md). Require a matching snapshot for execution
in this mode. Change the fingerprint domain from `rust-tests/v1` to
`rust-tests/large/v1` and report `buildProfile` as `large`. The two
profiles cover the same inputs including [fixture pins](0111-rust-fixtures.md).
Selection belongs to the CLI operator. Project files, guest replies and
failed attempts cannot change it.

The large Docker stage uses the same fixed program, isolated transport,
128 process cap and 64 KiB reply limit. Set memory and combined memory
plus swap to 6 GiB, temporary build storage to 3 GiB inside that allowance,
CPU quota to four, Cargo jobs to three and the whole guest deadline to
240 seconds per attempt. Build scripts and tests share those resources.
Allow for up to eight minutes of guest time per pair plus setup and
cleanup. The worker operator must account for other jobs sharing the host.
No network, host mounts, persistent build cache or new execution mechanism.

Keep both attempts independent and preserve the original verdict rules.
A successful retry with a different budget is evidence for that plan
only. A missing harness, an ignored test or a timeout still prevents a
pass. Resource changes alone cannot prove why a previous attempt failed.

## Checks and rollback

Check both sets of Docker arguments and deadlines. Reject standalone
requests, missing execution pins and pins exchanged between profiles.
Exercise passing and failing Cargo suites in fresh guests. Compare a
standard plan with the prior CLI. Omit the option and use the standard
plan to return to the original selection, identity and limits.

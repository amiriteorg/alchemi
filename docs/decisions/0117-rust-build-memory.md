# ADR 0117 — Report memory events during failed Rust builds

## Decision

A compiler error and a process killed during a large Cargo build can both
produce `buildUnavailable`. Keep that verdict and exit 2. Add optional
per-attempt evidence so an operator can choose an appropriate investigation
without exposing compiler output or automatically increasing the budget.

## Observation

The [fixed Rust guest](0110-rust-tests.md) reads its own cgroup v2
counters immediately before invoking Cargo or rustc and again on a
nonzero compiler command exit. Require a unified root view, the same
finite `memory.max` in both samples and positive changes in **both**
`oom` and `oom_kill` in `memory.events.local`. See the
[Linux cgroup v2 memory controller](https://docs.kernel.org/admin-guide/cgroup-v2.html#memory).
An OOM kill alone could reflect pressure outside the guest. The two
events do not identify the victim or prove why compilation failed.
A build script can consume memory deliberately.

Only the observed limit crosses the guest boundary. Never infer it from
compiler messages, a signal, a timeout or a missing guest response. Fall
back to the ordinary unavailable result when counters cannot be read.
The host checks `oomLimitMiB` against the requested [profile](0112-large-cargo-builds.md).
A different limit invalidates the response. This adds no host mounts,
extra builds, retries or changes to the execution policy.

## Consumers and compatibility

Version 1 plans, snapshots, successful reports and existing approvals stay
unchanged. Update strict readers before producing reports with the optional
field. Older MCP readers reject the extended attempt. New readers accept
old attempts with no observation. A single observed event remains visible
on its attempt without changing the paired build verdict.

Only two observed kills at the same limit in the same phase produce
`buildOom` in the [scheduled summary](0116-scheduled-rust.md) and
[agent results](0115-rust-agent-results.md). Keep instrumented results
separate. A failed instrumented pair leaves the probe incomplete. Require
operator review for any change of profile. Rolling back the guest and CLI
restores the original output while updated readers remain compatible.

## Checks

Run the 0116 suites, including `make check-rust-tests`. Cover malformed
or missing counters, existing events, one-sided increases, a changed limit,
a compiler error containing misleading text, mixed attempts, instrumented
build failures and cross-profile reports. Exercise real isolated builds
separately from simulated counter increments.

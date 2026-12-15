# ADR 0161 — Replay ignored Rust tests with a separate approval

## Decision

Rust tests can opt out of the default run because they need a particular
profile, extra time or external resources. Respect that choice by default.
Allow an operator to request `rust-test --check-ignored` for one package
or standalone file. Reject return probes and comparisons in this mode.
The operator must review prerequisites before enabling execution. Keep
the guest offline and leave devices, credentials and host mounts out.

Allow Cargo packages to select `--release-build` independently. This
invokes `cargo test --release` with the existing frozen build and
[large guest](0112-large-cargo-builds.md) limits. It uses three Cargo
jobs and does not apply the lean overrides. A release build can change
assertions, timing and code paths. It provides no performance guarantee.

Use the snapshot domain `rust-tests/release/v1` for release builds. Wrap
the selected snapshot with `rust-ignored-replay/v1` for ignored replay.
Each option requires its own reviewed snapshot for execution. Keep
existing profiles and payloads unchanged when neither option is present.
Carry both choices through scheduling, branch following and agent rechecks.

## Evidence

Run the default pair first. Only two matching complete results with
ignored tests and no failures permit two more fresh guests. Each extra
guest lists every harness and test, separately lists the ignored subset
and runs the whole suite with `--include-ignored`. Reject unexpected
identities or incomplete results. Reconstruct the original signature
by marking just the ignored subset as ignored and all others as passing.
Compare it with the original on the host. Require agreement on both
private signatures, harness counts and total test count. A change to
which test is ignored invalidates the replay even when counts agree.

Emit `ignoredReplay` only for an opted-in plan or run. Use `notRun`
when the original pair did not qualify, and `inconclusive` for missing,
inconsistent or still-skipped results. A pass requires the approved
minimum in both expanded runs. Keep the original ignored verdict and
exit 2 even when replay passes. A matching expanded failure takes
precedence over the minimum and produces `ignoredReplayFailure` and
exit 1. This identifies a failing suite. A previously passing test
could have failed in the expanded run.

Keep names, signatures, test output and compiler diagnostics private.
Readers validate visible counts, phase and outcome. They cannot infer a
private signature match from public counts or promote inconclusive data.
Keep memory observations separate for each pair.

## Checks and rollback

Run the [0160 suites](0160-lean-cargo.md) with the Docker fixtures.
Exercise swapped pins, changed identities, failed and successful
expanded suites, missing minimum counts and the scheduled handoff.
Upgrade readers before enabling either option. To revert, review a
new plan without the flags and refresh the receipt and agent binding.

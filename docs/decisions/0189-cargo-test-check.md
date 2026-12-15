# ADR 0189 — Check Cargo test targets separately from running them

## Context

A cold build of a large Cargo package can run out of memory while
generating code. The resulting evidence says little about type errors
in the project's tests. An independently approved compiler check can
give a contributor a location to investigate before repeating a costly
full build. It cannot establish that an executable will link, that a
particular test is present or that any test would pass.

## Decision

Add the operator command `rust-check`. Require a full local commit,
an exact package and an immutable Linux image. Reuse the
[committed source selection](0110-rust-tests.md) and
[fixture pins](0111-rust-fixtures.md). Bind the plan to the
`rust-check/test/v1` domain, commit, image and serialized guest inputs.
Require the reviewed snapshot and a local Docker socket for execution.
Do not start this command from another check or accept a test approval.

Run `cargo check --profile test --frozen --tests` on the selected
package in two fresh offline guests. Use two Cargo jobs to check independent
dependencies concurrently. Keep the memory, storage, CPU, process and time
limits and optimization overrides of the [lean build](0160-lean-cargo.md).
This policy applies only to the new command. Cargo can run build
scripts and procedural macros. No host paths, network or GPU access are
added. The guest does not invoke test executables. Features, generated
inputs and the contents of the image can all affect this check.

## Version 1 report

The `cargoTestCheck` report always has `behavior: "unverified"`. Report
the selected inputs, snapshot, fixtures and attempt stages. Never
include compiler messages, target names, guest paths or private signatures.
Each attempt is bounded to 2 MiB of Cargo stdout and 64 KiB of guest
output. Keep empty, malformed and incomplete replies unverified.

- A plan has `status: "notRun"` and exits 0.
- Require a successful exit, a final successful Cargo event, 1–64 unique
  test targets in the selected package, staged manifests and sources,
  and identical counts and target signatures in both guests. Report
  `checked` with the target count and exit 0.
- Require two unsuccessful Cargo completions with identical sets of
  1–64 primary locations for `diagnostics` and exit 1. Accept only staged
  Rust inputs, existing one-based lines and optional Rust error codes.
  The guest identifies the file by its index. The host resolves it against
  the committed selection. Different errors on the same line can have
  the same code. A location is a lead for investigation.
- Execution otherwise exits 2 with status `unverified`. A compiler error
  for a registry target can point to an image issue. Require a regular,
  unreadable Rust target under the image's Cargo registry and a unique
  matching lock record. Only identical observations in both guests can
  populate `unreadableRegistrySource`. The host extracts the package name
  and version from the pinned lockfile using a bounded record. An
  observation cannot prove the cause of the compiler failure. Unsupported
  lock formats or cache layouts can leave this field empty.

Only matching build observations can set `oomLimitMiB` (6144) or
`lowSpaceLimitMiB` (3072). Reuse the fixed guest's before and after
samples. Check memory and storage independently and withhold source
diagnostics on measured pressure. A host deadline is a separate stage.

Project code can influence compiler output. Treat the results as
diagnostic observations. Never grant repair proof, test credit or
authority to change an image based on this report.

## Compatibility and rollback

There is no change to the `rust-test` v1 format or snapshot IDs.
The inbox and MCP can recommend a separate plan after repeated memory
kills in an original lean build. Neither reader can execute the new
command or use its output as a Rust test receipt. No new data store,
dependency, scheduled job or automatic fallback is needed. To roll back,
remove the optional command from operator workflows and restore the
previous CLI and guidance together. Keep the evidence with its version.

Run the 0110 checks plus the Rust check unit tests, CLI test fixtures,
the MCP and standalone inbox advice tests. Compare a clean check,
a deliberate test type error and a build script failure. Check snapshot
separation, mixed evidence, invalid coordinates and private output.

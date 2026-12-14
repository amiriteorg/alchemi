# ADR 0110 — Repeat committed Rust harnesses offline

## Motivation

[Static test paths](0055-build-links.md) indicate which Rust tests might
exercise a change. A successful compilation cannot tell an agent whether
the tests ran or even whether Cargo found any.

## Inputs and authorization

Add a separate version 1 JSON command, `rust-test`. Require an operator
to select a full local commit, immutable Linux image, minimum passing
count (1–10,000, default 1) and exactly one scope. Use the existing Git
blob reader without checkout, filters or working-tree inputs.

* `--standalone` selects a single visible regular UTF-8 Rust file. Compile
  it as a 2024 test crate. No other sources or manifests are staged.
* `--package` takes one exact ASCII package name. Stage root Cargo.lock,
  Cargo manifests and visible rs and wgsl files across the workspace
  so local dependencies can build. Require the root manifest and lock.
  Exclude hidden paths, target, dist, coverage and node_modules. Reject
  symlinks at selected paths, files above 2 MiB, more than 1,000 inputs
  or a total above 8 MiB. No project Cargo config or toolchain override
  files are staged. Inspect planned files for missing fixtures or unusual
  source layouts before relying on a check.

A plan is read-only. Execution requires an explicit local Docker socket.
Bind snapshot identity to the versioned domain, commit, image, minimum,
scope and selected file paths and bytes. Check an optional snapshot pin
before launch. Never allow a project to supply a command, engine or image.

## Guest and result

Use [the existing isolated transport](0048-sandbox-runners.md). Each
attempt gets a fresh guest with two CPUs, 128 processes, 2 GiB memory,
1 GiB temporary executable build space and a 60-second total deadline.
The image supplies Python 3.11+, Rust, linker and any preloaded Cargo
cache. Keep dependency acquisition separate from testing. Only trusted
operators should provision images. Never pass credentials or the host's
Cargo home. Build scripts, procedural macros and tests are untrusted.

For Cargo use `cargo test --frozen --tests --no-run` with JSON messages.
Require a successful build, unique harness identities and executables
under the temporary build directory. Check each local manifest against
the requested package. Run each executable directly from its package
directory. This supports ordinary native libtest harnesses. Cargo-specific
runtime environment setup, custom runners, cross-compilation, doctests,
GPU access and alternative feature sets need separate evidence.

List tests before execution. Require unique names within each harness,
exact agreement between collection, per-test rows, summary and process
exit. Limit to 64 harnesses, 10,000 tests and 2 MiB stdout per command.
Compiler prose, raw stdout, test names and panic values stay in the guest.
Return counts and a private signature over harness identities, names and
outcomes. Compare signatures and counts across two independent runs.
Keep signatures out of CLI output. Treat unknown or truncated responses,
timeouts and malformed evidence as unverified. Project code can affect an
in-process test harness. This is diagnostic evidence, never repair proof.

Repeated matching failures exit 1. Otherwise any ignored tests, too few
passes or unavailable evidence exit 2. Require two complete matching
passes for exit 0. Plans also exit 0 with an empty attempts list and
unverified behavior. Invalid input exits 2 before producing a report.

## Compatibility and rollback

Existing commands and guests keep their stage settings and output.
No service, scheduler or worker gains execution authority. Omit the
command to revert to static traces. Reapprove the snapshot whenever
changing the image, project revision, test selection or minimum.

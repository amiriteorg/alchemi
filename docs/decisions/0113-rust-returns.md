# ADR 0113 — Observe early success in Rust tests

## Motivation

Libtest can report a passing test when a missing prerequisite causes
an immediate return. A static warning alone cannot determine whether
a particular run exercised that branch.

## Selection

Extend [rust-test](0110-rust-tests.md) with an optional
`--probe-returns FILE` for one literal Rust input. Use tree-sitter on
the selected committed bytes. Require 1–128 unambiguous return lines.
Recognize direct `#[test]` functions, allowing plain `cfg` conditions.
Look only at the first statement. Accept a simple if without an else
or a let with a diverging else block whose only statement returns
success via `return`, `return ()` or `return Ok(())`. Require subsequent
code. Avoid nested closures, helpers, additional attributes, generated
tests and macro expansion. Reject parse errors and overlapping sites.

Build a second payload in memory. Add directory creation statements
before the successful return and just after the guard. Use distinct
fixed names with numeric indexes in private guest temporary storage.
Keep all source and aggregate size limits. Require an execution pin over
the original snapshot, file and modified payload in a separate versioned
domain. A plan reports locations without launching a guest.

## Evidence

Run the original suite twice with the normal rules. Preserve every
nonpassing verdict and skip further execution in that case. Otherwise
run the instrumented copy twice in fresh guests with identical limits.
Budget up to four times the [per-attempt limit](0112-large-cargo-builds.md).
Each observed site must have exactly one directory. Missing markers,
files, symlinks, conflicting observations, changed tests, unequal
outcomes or unavailable results cannot pass. Compare private suite
signatures across all attempts. Require two identical position vectors
with a position for each selected guard. Keep those vectors, test names
and compiler output out of reports. Only report early line numbers when
all evidence agrees.

Both observed early returns and incomplete checks exit 2 with behavior
unverified. A return may be intentional. Reaching the statement after
a guard provides no evidence about later branches. Project code runs
with the same privileges as the test harness and can influence markers.
No new patch verification, execution permissions or automated decisions
follow from these observations.

## Compatibility and checks

Omitting the flag restores the existing plan, report and execution
cost. Verify plan separation, stale or absent pins, missing tests,
malformed markers, divergent suites, ordinary assertion failures,
successful fallthrough and repeated early returns in the 0112 suites.
Test the adapter independently on unsupported control flow.

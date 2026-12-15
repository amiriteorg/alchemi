# ADR 0191 — Share compiler observations with a coding agent

## Decision

An operator who runs a [Cargo check](0189-cargo-test-check.md) can
share its outcome without giving an agent a Docker socket. Keep the
[scheduled test report](0115-rust-agent-results.md) independent. A
compiler location is a lead to investigate. A successful type check
cannot prove that any test would pass.

## Reading the evidence

`rust-check-read` accepts up to 1 MiB of the original pretty JSON on
standard input and requires the operator's SHA-256. Require a v1
result with exactly two attempts. Reconstruct the frozen source and
fixture selection, package, image and snapshot identity from the
reported commit and local Git. Check the original encoding and reject
unknown fields, plans, inconsistent stages or impossible counts.

Validate repeated diagnostics against the committed Rust files,
including ordering, line bounds and optional error codes. Check an
unreadable registry source against its exact lockfile entry. Require
the matching memory limit and a unique locked dependency for a
[compiler candidate](0190-compiler-memory.md). Keep a mixed or
inconclusive result unverified even when both public stages match.
Private compiler signatures are unavailable to readers. Only the
operator can vouch for the execution and the original observations.

Emit a compact summary with the digest, commit, package, snapshot
and observations. Omit the full input list, image and fixture pins.
A validated report exits 0 regardless of compiler outcome. Invalid
input exits 2. There is no execution mode.

## Agent connection

Accept one `--rust-check-evidence SHA256=/absolute/result.json`
outside the checkout. The MCP server rereads the file on each call,
checks its original bytes and uses the CLI reader. Advice comes
from the trusted server. The tool takes no arguments. The
[setup probe](0179-agent-report-setup.md) compares the direct result
with the inbox when connected and checks the file again before
writing settings. Require the same commit across evidence types.
Python and Cargo use independent snapshot domains.

The hourly connection rechecks origin, scope and review around each
direct read. Manual and scheduled direct reads describe the pinned
historical commit. Never attach a mismatched report to a new brief.
Withhold stale or clock-skewed inbox observations. A damaged or
mismatched pin produces a warning and leaves independent results
available. Queue one investigation for an unresolved compiler check.
No approval, patch, test result or automatic recheck follows from it.

## Rollback and verification

Remove the flag and regenerate private settings to disconnect the
report. No worker migration is required. Run the 0179 setup checks
and Cargo check CLI tests. Cover a matching historical result, bad
digests, input drift, wrong locations, missing package identities,
mixed stages, report replacement, branch rotation and preservation
of scheduled failures.

# ADR 0165 — Identify repeated Rust runner deadlines

## Context

An operator investigating a cold build received the same result for a
Docker invocation that exhausted its time allowance and one that could
never start. A retry can cost several minutes per guest. Operators and
agents need to know which observation led to an unverified result.

## Decision

Use the existing host wait loop. Only a successful poll that finds the
child still running at the process deadline raises a typed timeout.
Keep the existing termination and container cleanup paths. A failed
poll, launch error, nonzero process exit, oversized output or failed
pipe read cannot create this observation. Discard partial output.

Only the CLI can construct a Rust `runnerDeadline` attempt. Reject that
stage in guest JSON. Check `limitSeconds` against the approved budget
(60 for standard, 240 for large, lean and release). Keep image pins,
snapshot domains, time limits and attempt counts unchanged. A runner
deadline spans the entire invocation. It does not identify the step
that consumed the time or establish that a test started.

Two original deadlines yield `unverified`, reason `runnerDeadline`
and exit 2. A mixed pair remains inconsistent. A deadline during a
guard probe leaves it incomplete. A deadline during an ignored replay
keeps the original skipped outcome and the replay inconclusive.
Summarize deadlines only when both attempts in one phase and image
agree. Keep each side of an image comparison independent. Reproduced
test failures retain priority over resource advice.

## Checks and rollback

Run the [storage](0163-rust-build-space.md) and
[agent setup](0164-rust-agent-setup.md) suites. The live Rust test
waits for two standard deadlines using a synthetic sleeping test.
Check a nonzero exit, invalid replies, swapped budgets, mixed pairs
and both readers. No host paths, compiler prose or names enter the
observation.

This adds a stage and reason to the version 1 Rust report. Older
strict readers reject them. Upgrade the worker, offline inbox and MCP
before the CLI. Existing approvals and receipts remain valid. To roll
back, restore the previous CLI and regenerate affected receipts before
restoring older readers.

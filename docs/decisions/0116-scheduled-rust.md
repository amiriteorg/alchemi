# ADR 0116 — Repeat an approved Rust run after an Autopilot scan

## Decision

Reuse the [Rust plan and result checks](0115-rust-agent-results.md)
on a dedicated Docker worker. A scheduled job has one repository ID,
an optional pull request number, one reviewed report digest and one
immutable image. The operator owns the schedule, private files and socket.
Keep the static scanner and read-only agent independent of Docker.

## Execution

Use the [scheduled selection](0100-scheduled-selections.md) scan checks
for a completed, recent brief. A different head requires fresh approval
before fetching code. Fetch the exact commit anonymously without a
checkout. Rebuild the plan from Git and compare the selection, inputs,
fixtures, build settings, image, minimum and probe against the approval
before starting isolated attempts. Preserve the Rust CLI verdict, including
an unverified run when the probe observes a successful early return.
This tests only the approved head. It does not evaluate a merge result.

Lock one output per repository and PR. Invalidate previous results at
startup, recheck the scan and PR identity after testing, then atomically
replace the private record. Keep the report out of console summaries.
A changed scan or interrupted run cannot leave an earlier pass in place
after invalidation. An operator must confirm the worker has stopped before
clearing an abandoned lock.

## Agent reads

Reconstruct the approved plan from local Git on every inbox read. Check
the receipt against the digest, repository, commit, brief timestamp,
PR details where present, exit code and result. Require ordered times
within two hours, with at most one minute of clock skew. The operator
must protect the receipt and transport. Its approval digest identifies
the plan and cannot authenticate guest execution.

Omit missing or invalid scheduled evidence and request a refresh or a new
approval. Keep independent contract results, direct reads of the approved
report and explicit rechecks separate. Never infer a verified repair.

## Verification and rollback

Run the 0100 and 0115 suites and the full profile. Enable
`ALCHEMI_RUST_MCP=1` for `make check-mcp check-github-org-runtime`.
Exercise lock contention, changed heads, PR target rotation, stale or
malformed receipts, guard exits and an older passing approval.
Stop the scheduled job, remove `--inbox-rust` and restart the agent
server to return to reading the operator report directly.

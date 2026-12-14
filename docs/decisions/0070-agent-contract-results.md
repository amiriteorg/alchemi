# ADR 0070 — Scheduled results in the agent inbox

## Decision

An agent needs the [scheduled checks](0069-scheduled-contracts.md) on
the reviewed commit as well as a fresh comparison of its work. Extend
[the existing tool](0067-agent-inbox.md) with an optional `scheduled`
field. Only an operator may configure `--inbox-tests FILE`, together
with the existing static brief and repository flags. The MCP client
cannot select a path or initiate a connection to a worker.

Read both external files anew on each call under the same 64 KiB limit.
Keep both outside the checkout. Accept a version 1 contract record
or its standalone JSON export. Require the exact repository and commit
of the validated static brief. Reject invalid counts, repeated recognized
labels, reversed timestamps and incomplete records. Check the original
inventory and test timestamps independently against the two-hour age
limit and one minute of clock skew. Withhold unavailable or stale results
and retain the static review with a warning. A valid contract record
is historical evidence for the stated commit even on a dirty checkout.
It cannot verify current behavior or a repair.

Only relay recognized case, journey, API step, input and project check
labels. Preserve totals for hidden or truncated results. The fixed local
guidance distinguishes a failed case from a failed script, which can
also indicate an incomplete toolchain. Never relay arbitrary advice,
exporter warnings or commands. The agent sees commit and contract hashes,
the image ID, timestamps and bounded identifiers. The operator is
responsible for trusted exports and selecting the intended contract
and image. Matching unsigned identifiers does not authenticate a report.

## Verification and rollback

Run the ADR 0067 suites, including the stdio client tests for file
rotation, stale data, wrong commits, malformed reports and dirty trees.
To return to static-only feedback, remove the optional flag and restart
the MCP server. The worker and existing exports need no migration.

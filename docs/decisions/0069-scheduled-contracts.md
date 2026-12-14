# ADR 0069 — Scheduled contract checks for one public repository

A static review cannot answer whether a documented behavior works. Keep
[Autopilot](0066-autopilot.md) static. Give the trusted host a separate
one-shot command and the agent a separate result.

## Operator boundary

Run `tools/autopilot-checks.mjs` as a regular operator on the worker
host. Use a reviewed checkout, the matching release CLI, Node 22+, Git
and a local Docker Engine. Docker access is privileged. Only the operator
controls the schedule, GitHub owner/name and numeric repository ID,
absolute contract path, SHA-256 of the approved bytes, local image ID and
socket. Store contracts outside project checkouts. The host writes a
private copy of the matching bytes for the reviewer. Do not select
contracts from project files or dynamically compute the approved digest
inside the scheduled job.

The latest completed scan supplies one Git commit. Require the exact
project identity, a complete inventory for that project and a matching
report pointer. Another project's failure can leave the owner incomplete.
Refuse a running or failed scan, a review over two hours old or a clock
more than one minute ahead. Check again before publication. Fetch the
selected SHA anonymously through the existing Git transport. No checkout,
token, branch update, project command on the host or Docker socket in
the static worker. A private repository inaccessible anonymously cannot
produce a pass.

## Evidence

Run the committed CLI nightly review in a private temporary directory
and check the JSON and SARIF bundle. Require the same source and contract
snapshot, image, suite and outcomes on both attempts. Missing outcomes,
skips and unverified checks cannot pass. Count case results, input
preservation and project checks separately. A static finding can leave
the inventory at review even when the contract passes. A failed
contract alone does not establish a regression or verify a patch.

Publish a version 1 contract record by rename in
`~/.local/share/alchemi-tests/OWNER/NAME.json`. Replace old evidence with
an unverified running record before reading the contract. On failure
publish only the stage and unverified status. On completion include the
commit, review and result times, project ID, image and contract digests,
counts and up to 12 bounded labels per outcome. Discard the temporary
review. Keep the existing static brief and MCP schema unchanged.

## Operations

The job exits 0 on pass, 1 on reproduced failure and 2 on incomplete
evidence or startup error. The reader's exit codes are in the
[guide](../../README.md#schedule-contract-tests). Check scheduler health
independently. Invalid arguments or an inaccessible destination may
prevent writing a new record. Concurrent jobs refuse the same project
lock. After an interrupted job, check for active reviewers and guests
before removing an abandoned empty `NAME.json.lock` directory. Stop the
schedule to roll back. Archive its result outside the inbox. Stopping
the static worker alone can leave a fresh commit available briefly.

Run the ADR 0064 suites. Exercise a changed expected answer and verify
the failing case in both attempts. Check missing pins, stale, changed
and incomplete inventories, contract mismatch, interrupted and concurrent
runs, and matching, divergent and dirty checkouts.

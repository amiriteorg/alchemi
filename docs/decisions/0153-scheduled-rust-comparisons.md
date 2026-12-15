# ADR 0153 — Deliver paired Rust guard checks through Autopilot

## Decision

Use the [paired plan](0152-rust-guard-comparison.md) as the approval for
one scheduled Rust job. A matched suite in one environment can still
skip checks in another. Keep both observations together from execution
through agent triage.

The worker accepts the exact pretty JSON of a plan with two distinct
immutable image IDs, both snapshot IDs and no attempts. Require its
SHA-256, the original image and an explicit `--rust-compare-image`.
Batches require `--rust-suites --rust-comparisons` and `rust.compareImage`
for each paired project. Single-image jobs retain their existing contract.
Reject unused flags, an incomplete pair or a completed comparison as a
plan. Scope and freshness follow [ADR 0116](0116-scheduled-rust.md).
A moved head requires a new approval.

Before execution, reconstruct the entire pair against one Git commit
and compare it with the approval. Invoke the CLI once for both images.
Allow up to eight guest deadlines plus setup and cleanup. Validate both
results, the overall verdict and the public line differences. The CLI
alone checks private harness identities. An explicit `differentSuite`
must survive equal public counts. Recheck the approval and scan before
publication. A failure to validate either side invalidates the pair.

## Delivery and interpretation

The local worker receipt contains the complete comparison. The private
[batch handoff](0151-rust-batches.md) carries only per-side observations,
verdicts and the comparison. Omit package names, paths, fixture pins,
image IDs and input lists. Bind the report to the project, revision,
brief, timestamps, approval and receipt digests. The offline queue checks
counts, probe positions and comparison consistency. It relies on the
worker for snapshot bindings and private test identity.

The MCP server needs the separate paired plan. It reconstructs both
snapshots locally, including the guard locations, and restores each
side from the approved plan. The scheduled summary goes to the inbox.
A direct approval read describes the original plan only. Rechecks via
MCP are disabled for pairs. Setup requires agreement between the offline
queue and MCP for both observations, all changed lines and the verdict.
A failed or missing Rust comparison never replaces independent contracts.

An alternative failure may reveal a missing prerequisite. Do not assign
a specific failure to an early return in the other image. Only matching
private suites permit line differences. The next action calls out the
affected image and the first line in each group. Reaching the statement
after a guard cannot verify a repair or later assertions.

## Verification and rollback

Use the fixture images from ADR 0152. Run the 0151 and 0152 checks with
`ALCHEMI_RUST_MCP=1` and `ALCHEMI_RUST_COMPARE_IMAGE` set. Exercise
changed approvals, movement, alternate failures, repeated passes, equal
totals with different identities, malformed receipts, omitted evidence
and read-only setup. Upgrade readers before enabling comparisons.
To roll back, remove the comparison flag and second image, approve a
single-image plan, refresh the batch and regenerate agent configuration.

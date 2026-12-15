# ADR 0164 — Keep agent setup available during Rust approval review

## Context

A [followed branch](0154-rust-stable-inputs.md) can have fresh contract
results and a worker request for review of new Rust inputs. The offline
inbox and MCP both identify this situation. The [setup probe](0144-agent-setup.md)
rejected that warning and also rejected valid Rust observations added
after its original count comparison.

## Decision

Accept an explicit `rust-approval-required` warning when the operator
omits both Rust arguments. Require the standalone reader, MCP inbox and
next actions to agree on the warning. Require no Rust summary, result
tool or execution access. Retain the checkout, numeric project ID,
generation and contract checks. Continue to reject unavailable receipts,
invalid digests, mismatched projects and stale handoffs.

Print a reminder on stderr so JSON or TOML remains usable. A pending
connection has no mechanism to inherit a later approval. Repeat setup
with the separate report and digest once new results exist.

For approved reports, compare each image's observations separately.
Project the replay status and only conclusive expanded counts into
the offline reader's format. Compare memory and build space evidence
including phase, capacity and any matching build profile. The server
still reconstructs the approved inputs before accepting a receipt.
Keep the original suite verdict independent of a replay.

## Checks and rollback

Run the setup tests, `make check-mcp` and `make check-github-org-runtime`
with Rust enabled and both fixture images. Exercise pending approvals,
incorrect plans with identical budgets, damaged receipts, single and
paired images, inconclusive replays and separate pass and failure cases.
Restore the previous setup tool to revert. Existing clients retain
their launch arguments. No service changes or approval migration.

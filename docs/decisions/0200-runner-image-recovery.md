# ADR 0200 — Retry interrupted jobs with inconclusive reports

## Context

The [monitor](0157-image-inventory.md) tracked missing images when
an optional job produced no receipt. A Python integration can instead
return an empty observation for each attempt. A Rust runner can report
that it was unavailable twice. Both jobs then had valid receipts, so
agents missed the image warning and recovery waited for the hourly run.

## Decision

Keep the receipt. For an unverified integration, require incomplete
diagnostics and two null observations on every file. For an unverified
Rust job, require two `runnerUnavailable` attempts on the affected side.
Check original and alternative images independently. A partial attempt,
build failure, changed collection or pending approval does not qualify.
Keep existing selection, isolation and contract rules.

Use the same bounded inventory sample and status codes. Only report
affected roles whose image IDs are absent or whose inventory was
unavailable. The monitor and batch summary use the existing `imageIssue`
field. Inventory is an observation and cannot prove causality. A change
in inventory triggers fresh work under the normal approval and identity
checks. A listed image cannot turn an incomplete job into a pass.

## Scoped handoffs and compatibility

Older MCP readers reject image roles that already have receipts. Keep
their scoped summary unchanged. When new roles qualify, also write a
private, compact `metadata/runner-images.json` with version 1, the
`summarySha256` of the exact scoped summary bytes and an `issue` with the
full status and roles. Include no image IDs, paths or instructions.

The extended observation must preserve the original status and roles.
Readers verify the digest, role set and corresponding receipts before
using the additional roles. An absent, malformed or mismatched file
leaves the original observation and job results in effect. The digest
binds files within a generation. It does not authenticate the producer.
Protect the directory and expose only a single project to its agent.

[Setup](0199-agent-image-interruptions.md) still probes the actual server
and requires independent Rust approval. Only original missing-receipt
roles may account for absent files. No new execution grant is implied.
Upgrade readers first for full guidance. Older scoped readers ignore
the new file. Older batch readers may omit guidance for a mixed issue.
Rollback uses the previous worker and readers with a fresh output root.

## Verification

Run the 0199 suites with Docker. Check absent IDs, a simulated return
followed by another unavailable result, independent comparison roles,
tampered files, missing approvals and a passing independent contract.
Compare scoped outputs against the previous reader on matching commits.

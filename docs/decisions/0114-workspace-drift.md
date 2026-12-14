# ADR 0114 — Explain a rejected workspace plan

An operator needs to distinguish changed inputs from a test failure.
Keep the [workspace policy](0072-nightly-workspaces.md) and the existing
nightly exit codes. A diagnostic does not authorize an update.

## Evidence

With `ci --nightly --spec ... --workspace ... --workspace-diagnostics`,
count SHA-256 differences only after validating the approved plan, image,
complete file selection and Git inputs. On a mismatch emit a single JSON
object on stdout with `workspaceDrift.changed` and `workspaceDrift.total`.
Return 2 before guest execution and before writing the bundle. Missing,
invalid and newly discovered inputs still reject the run without counts.
Without the flag, preserve existing CLI output.

The trusted worker captures this stdout in its private temporary directory.
Only accept a bounded diagnostic on exit 2 with matching total and plan
digest. Recheck the scan before publication. Keep the v1 incomplete
contract envelope with a null head and review stage. Its optional
`workspaceDrift` contains both counts, attemptedHead, reviewedAt and
workspaceSha256. Include pull, base and briefAt for a PR. Never parse
stderr or relay paths, per-file hashes, messages or commands.

## Readers and rollout

Upgrade the standalone and MCP readers first. Old incomplete records
remain readable. Older strict readers may reject the additional field.
Deploy the matching CLI and worker together. Roll them back together
to return to generic incomplete reports. No data migration is needed.

The standalone reader checks scope, labels stale and mismatched evidence,
and always exits 2 for a valid incomplete record. MCP shows the counts
and fixed local guidance only for the matching fresh brief and revision.
PR data must match that exact scan, even when two requests share a head.
Keep the tests-unavailable warning, withhold scheduled outcomes and
preserve the independent static comparison. Never generate or install
replacement pins as part of this job.

Run the CLI review tests, the [organization suites](0064-github-organization.md)
and [agent checks](0104-agent-next.md). Exercise rejection with an
absent socket, changed lockfile, malformed counts, mutated plan, rotated
scan, stale report and mismatched PR through the worker and both readers.

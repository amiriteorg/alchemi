# ADR 0227 — Deliver GitHub App reviews to project agents

The [App job](0226-github-app.md) creates a new run directory on every
poll. Giving agents access to that directory exposes sibling projects
and requires a configuration change every hour.

## Decision

Reuse the [per-project delivery protocol](0148-agent-delivery.md) behind
an optional absolute `--agent-directory`. Keep the batch scope unchanged.
Bind App roots to the App ID, installation ID, owner and sorted repository
IDs and names. Lock before authentication. Check names against the live
installation even when PR discovery is off. Recheck the approved file
before publication. The operator controls the files and parent directories.

After confirmed revocation, stage only the generated static JSON briefs,
checking repository, revisions and PR identity. Keep behavior unverified.
Publish a new generation per ID, including empty ones. Omit incomplete
branch inventories, mismatched branch pins and PRs without confirmed
delivery. A good PR brief survives an unrelated branch gap and vice versa.
A closed PR disappears even when the branch commit has not changed.

Switch each relative link atomically. A crash during publication can
leave different projects on different generations. The run record
describes the scan, not receipt by an agent. Monitor job failures and
age independently. Readers retain their existing two-hour limit.

## Verification and rollback

Run `make check-github-org check-github-org-runtime check-github-review check-ci check-review check-mcp`
and the full profile. Exercise CLI reads and MCP setup, independent
partial results, closed PRs, stale scope, failed revocation, concurrent
writers and directory isolation. Check live delivery separately.
Disconnect the project mounts and omit the flag to revert. The operator
retains old generations for in-flight readers.

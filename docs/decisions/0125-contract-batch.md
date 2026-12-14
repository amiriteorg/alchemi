# ADR 0125 — Review and test an approved group of public projects

## Decision

An hourly scan and a separate test schedule can leave agents without
current evidence on an active branch. Add an optional one-shot host
command for [the queue](0124-agent-queue.md). This job starts a fresh
inventory and runs sequentially. The operator controls the interval.
No GitHub writes, model, webhook or always-on service is required.

The operator supplies an absolute path to a private, regular JSON file
of at most 64 KiB, its SHA-256, an absolute local Docker socket and a
dedicated private directory. Review and pin these bytes outside all
project checkouts. Version 1 accepts one organization or user and 1–20
unique names and numeric IDs. Pin every contract and optional workspace
separately. Images are immutable local IDs. The job accepts no scripts,
URLs, execution flags from project files, or credentials. A plan change
requires independent review and a new digest.

## Execution

Use [anonymous discovery](0064-github-organization.md) before the scan
and again before exporting results. Only the named public repositories
with matching IDs are eligible. Exclude forks, disabled and archived
repositories. Sample HEAD using Git over HTTPS without credential
helpers, redirects or inherited Git settings. Reject ambiguous results.
This takes two API listings per batch, including any extra pages.
Observations are per project. A branch can advance after sampling.

Use the existing static cycle in a fresh private directory without a
prior baseline. This produces inventories only. Run [scheduled contracts](0069-scheduled-contracts.md)
against the scanned commits. Each project must independently pass the
existing identity and evidence checks. Only the separate runtime step
receives the operator's socket. The installed static container, hourly
history and regular receipts are untouched. Discard temporary review
bundles at the end. Never publish evidence for an unconfirmed revision
or a stale brief. Retain the current static review if runtime evidence
alone is incomplete.

## Output and compatibility

The new command prints one JSON summary on completion and saves it at
`latest/metadata/summary.json`. It includes version, plan digest, finish
time, exit code and one row per requested project. Each row gives the
project, ID, sampled head or null, behavior and the available verdict,
counts or incomplete reason. Missing evidence wins over failures when
choosing the exit code. See [the operator guide](../../README.md#scan-and-test-several-projects-together).

Keep version 1 briefs in `agents/NAME.json` and version 1 test receipts
in `NAME.json` under the same export. Use a separate metadata directory
so projects named heads or summary cannot collide with job output.
The offline map in `metadata/heads.json` contains every selection. An
unavailable tip uses the explicit object `{"id":123,"unavailable":true}`.
The updated reader skips that project's files and reports a warning.
Older readers reject such a map. Existing complete maps, receipts,
single-project jobs and the installed worker keep their original formats.

## Operations and verification

Use one job per output directory. Once configuration passes and the
job acquires the directory lock, detach the prior latest pointer. Publish
a new link only after writing the complete generation. Configuration
errors, overlap and pause can leave the prior generation in place.
Monitor scheduler exits and compare plan digest and timestamps. Keep
the directory private. Older generations are retained for operator
cleanup. After interruption verify no job or guest remains before
removing a stale `.batch-lock` or cleaning temporary files. Stop the
scheduler to roll back and resume the original jobs with their own
report directories. The batch never changes their approvals.

Run the ADR 0067 suites. Simulate replacement, changed commits, lost
access, wrong digests, overlap, partial exports and metadata collisions.
Verify a repeated failure and the corrected commit through the actual
isolated runner and standalone queue.

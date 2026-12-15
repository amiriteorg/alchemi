# ADR 0142 — Scheduled Python integration checks for one commit

## Context

A test can need a packaged plugin, an executable temporary directory or
an image with offline scanners. A scheduled selection can still fail in
its original environment. Operators need repeatable evidence in a second
environment without granting additional permissions to an agent or to
future commits.

## Decision

Add an independent default branch job to the trusted worker. The operator
reviews a private plan and pins its SHA-256 outside the repository. The
plan specifies the project name and numeric ID, one commit and snapshot,
a Docker image, Python framework, optional import root, input manifest and
one to four distinct test files with exact collection counts and suite
identities. Keep the file in an operator-controlled directory and require
mode 0600. Limit it to 256 KiB of compact UTF-8 JSON with a final LF.
Require separate worker flags for [temporary commands](0139-generated-helpers.md)
and [package inputs](0140-package-files.md). No PRs, replay, fixture
comparisons or arbitrary commands. A report cannot authorize this job.

Check the private scan, owner, project ID, default branch brief and
approved commit before fetching. Reuse the two-hour freshness limit.
Fetch into a disposable repository without checkout. Recompute the
snapshot and confirm all selected paths using the trusted CLI. Run each
file separately with the reviewed manifest on stdin. The CLI checks
committed inputs and runs two fresh guests per file. Require matching
diagnostic reports, settings, file order, trial counts and exit codes.
Even a larger or equal-sized passing collection cannot clear the gate
if its identity differs. Incomplete work, skipped cases or a collection
change take precedence over a repeated failure in the overall verdict.
Keep observed counts and the raw per-file outcomes visible.

Invalidate previous results under a per-project lock before work. Recheck
the scan and plan before atomically publishing a private receipt of at
most 2 MiB. Keep the plan and raw runs local. The summary on stdout
contains counts and identifiers. The worker and its private result
directory are trusted. A plan digest cannot authenticate results written
by a compromised worker. Keep the Docker socket off the static scanner
and the agent. Treat the guest image and every staged input as visible
to all guest code.

## Agent behavior

Use the approved plan digest at MCP startup. On every read validate the
receipt against the matching brief and timestamps, check the embedded plan
and all results, and replan against local Git. Omit an unavailable result
and warn. Keep the [normal selection](0100-scheduled-selections.md),
[operator reports](0141-operator-evidence.md) and static findings separate.
Only return bounded summaries, observations and fixed guidance. A pass
applies to the named tests at the named revision. It cannot verify a
patch, replace a failing control or prove adequate coverage.

## Verification and rollback

Run the 0097 and 0100 checks with `ALCHEMI_INTEGRATION_MCP=1`. Cover
rotated approvals and scans, omitted privileges, changed test sets,
skips, incomplete trials, mismatched snapshots and a two-file Docker
run. Stop the job and remove the two additional inbox flags to roll back.
No service installation, schema migration or changes to the monitored
repositories are required.

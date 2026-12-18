# ADR 0225 — Check required repositories independently of scan history

A collector with reduced visibility can miss the same project in every
run. [Triage](0219-organization-triage.md) can detect a loss relative to
an earlier run, but cannot infer the intended scope from two partial lists.

## Decision

Accept a separate, optional operator file in offline triage. Match the
organization and require a completed inventory for each numeric repository
ID. Names are labels for a missing ID. They confer no access or identity.
An optional head per ID lets an operator require an exact revision.
Show the actual evidence on mismatch, withhold that project's task copy
and count at most one gap for the project even on a partial run.
Allow extra projects and keep all existing policy checks on them. Count
a lost ID once even if it is in both the scope and the previous run.
A row without identity remains an independent gap.

Compare the trusted current queue generation time to the operator clock
at evaluation. An expired or future generation adds one run-level gap
and disables copying tasks. Preserve static evidence for investigation.
The time limit describes a bundle, not individual commit freshness or
the completeness of GitHub discovery. Re-evaluate on every gate. A stopped
scheduler still needs an independent monitor.

The optional coverage field extends the private v1 report for the JSON
reader and local HTML. Existing callers, including the three-argument
library call, keep the same output shape and policy. There are no new
network, execution or publication permissions. A separate live GitHub
lookup would make offline triage depend on the collector's credentials
and could reproduce the same omissions.

## Verification and rollback

Run the organization triage cases in `tools/github-org.test.mjs`,
`make check-github-org`, the full profile and the offline desktop and
phone checks in [the guide](../triage.md#verify-the-dashboard).
Check a first scan, repeated omissions, renames, replacements, invalid
scope, time limits and simultaneous blockers. To roll back, remove
`--expect` or the fourth argument and create a fresh inbox. This restores
history-only coverage. No stored bundle needs migration.

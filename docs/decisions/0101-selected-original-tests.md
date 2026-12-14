# ADR 0101 — Replay original tests in a selected Python run

## Decision

An edited assertion can pass with the same test identity and broken
behavior. Extend [selected tests](0097-agent-test-results.md) with an
opt-in comparison using the [original test conventions](0056-original-tests.md).
Keep ordinary reports and startup defaults unchanged.

Require both committed revisions and their planned snapshot IDs plus
`--diagnose`. Recheck both revisions before emitting a report. Compare
visible Python files in the manifest scope, or all visible Python files
without a manifest. Use the existing test path rules, including test
directories and conftest.py. Refuse more than 256 changed test paths
or more than 64 KiB of path names. Explicit targets and manifest roots
must remain available. A removed target cannot silently drop out.

## Evidence

Run the candidate as usual. If any recognized input changed, repeat the
entire selection on the approved tree and on the candidate with the
original tests and helpers restored together in memory. This restores
deleted helpers and removes additions within scope. Reuse fixture and
shell pins. Never check out a mixed tree or execute project code on the
host. Use two fresh guests per file per configuration, at most 384 guests.
Bind the mixed run to ordered Python paths and content hashes before
test loading. Bind the report to both revisions' snapshot IDs, the
baseline commit and the separate selection IDs.

Require repeatable trials, equal test identities and counts, and no
skips to compare groups. Otherwise return unverified (2). A comparable
failure of either test version on the candidate yields failed (1).
If both pass, return passed (0) even if the original code failed. Keep
the control visible so a pre-existing failure is distinguishable from a
new one. When no recognized input changed, omit the two extra groups
and preserve the ordinary candidate verdict.

## Operators and agents

Start with a pinned ordinary Docker report. The operator enables
`--replay-original` for the [scheduled job](0100-scheduled-selections.md)
or `--test-replay-original` for direct MCP rechecks. Require the complete
selection. Validate the repeated control against the approved observations
and diagnostics, verify the group order and verdict, and rebuild guidance
locally. Leave the inbox read-only. Changed inputs prevent a scheduled
pass even when both sets pass. A comparable original failure still fails
the job. Keep existing report size and freshness limits.

An earlier expectation may be obsolete. Helpers outside recognized
paths can change behavior, and unrelated changes under test directories
can trigger extra runs. This comparison proves neither intended behavior
nor repair quality. Keep repair verification independent.

## Verification and rollback

Run the 0099 and 0100 checks and the original_assertions integration
test with unittest and pytest. Cover a weakened assertion, helper edits,
changed collection, stale pins, renamed targets, malformed groups and
a run without changes. To roll back, remove both operator options and
regenerate ordinary scheduled results before reverting clients.

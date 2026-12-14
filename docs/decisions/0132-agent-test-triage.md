# 0132. Diagnose selected Python failures in offline handoffs

## Problem

The [batch](0130-batch-python-suites.md) gives agents a count of failed
cases. That count can stay flat when one case breaks and another recovers.
A changed test can also hide a failure against the original assertions.
Agents need the test revision and supporting locations without an
operator plan, a model service or access to a container runtime.

## Decision

Allow the operator to add `--compare-cases` to `--py-suites`. Require
the same plan, review, repository identity, approved report and image.
Use the [scheduled comparison](0108-replay-case-changes.md), including
original replay. Require the mode in both the bound receipt and the
project summary when a comparison is present. Retain the existing
ordinary replay mode by default. A failed input check remains unverified.

The offline reader verifies the receipt digest, selected test order and
scope, repeated outcomes and group consistency. For each comparison,
check that the approved control and the run with approved assertions
agree on collection and skip counts. Require consistent failure IDs and
transition totals. Case identities and skip identities are checked inside
the runner. The offline reader cannot rederive them. A null delta means
incomparable. Withhold the verdict even if other files have usable counts.

The optional `selected.caseChanges` totals cover comparable files only.
Report `comparedFiles` and `incomparableFiles` separately. Group by file
in private handoffs and in the queue with `--file-review`. Suppress paths
in the aggregate view. Start with newly failing cases. Separate current
test diagnostics from approved tests replayed against the proposed code.
Each diagnostic commit identifies the source of the test file. Equal
commits measure repeatability and cannot establish historical change.

## Trust and rollback

Rebuild suggestions from a fixed local vocabulary. Emit bounded line
counts on the selected test only. Lines may explain a subset of failures
and cannot be assigned to individual transitions. Never output diagnostic
prose, new input pins, individual case identities or source text. Preserve
contract results when a selection is invalid. No automatic edits or
execution occur in the reader.

Exercise exchanged failures, weakened tests, interrupted runs, bad
controls, scope changes and untrusted text. Compare the project handoff
with the queue and the scheduled MCP tool. Upgrade the standalone reader
before enabling comparisons. To roll back, remove the comparison flag
and regenerate ordinary receipts. No approval file needs to change.

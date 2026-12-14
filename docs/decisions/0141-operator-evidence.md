# ADR 0141 — Independent operator test evidence in MCP

## Context

Integration suites may require distinct images or one guest per file.
A scheduled job and an operator can observe different results at the same
commit. An agent needs both observations before proposing changes to
assertions or dependencies.

## Decision

Accept up to 16 repeatable `--test-evidence SHA256=/absolute/path`
arguments at server startup. Operators choose the repository and reports
and must review their provenance. A digest only detects changes to bytes.
The new tool has no input arguments. The reader never submits commands
from the report, grants rechecks or uses a socket.

On every request apply the [single report](0097-agent-test-results.md)
checks to each external file, including the 1 MiB per-report limit,
original compact encoding and verdict validation. Require one commit
and snapshot, distinct selection IDs and no overlapping test paths.
Replan the union once with the trusted CLI, subject to a 64-file and
64 KiB path budget. Reject the entire set on any discrepancy. Exclude
fixture experiments and original assertion comparisons because their
verdict includes additional observations. Keep using the dedicated
single-report reader for those comparisons.

Return per-report IDs, image, backend, framework, minimum, helper mode,
package file count, test paths and repeated observations. Include fixed
local advice and approved line counts. Omit external paths, input names,
source, failure messages and report-provided suggestions. Add repeated
file counts once. Different files can still exercise the same behavior.
An unverified file keeps the set unverified even when another file has
a repeated failure. The failed count remains visible. This evidence
covers historical selections only and cannot establish a repair.

## Scheduled results

Keep the [scheduled selection](0100-scheduled-selections.md), contract,
challenge, working tree and operator observations independent. Include
operator results only with a fresh matching brief. Withhold an invalid
set with `operator-tests-unavailable`. Preserve the other sources.
The standalone tool can still display valid historical observations.

For a matching current test file, compare the operator settings against
the approval validated during scheduled replay. Show changed setting
names without revealing their values in the comparison. Compare repeated
current observations only. Report mismatched suite identities or sizes
before comparing failures, failure digests and skip counts. Skip counts
cannot establish which tests skipped. Differences do not prove causation.
Keep the five-action limit and leave the scheduled verdict unchanged.

## Compatibility and checks

Remove the startup flags to roll back. Existing clients need no flags
or additional runtime. Run the 0097 and 0067 suites. Check independent
results, changed report bytes, stale briefs, duplicate or uncommitted
paths, mixed revisions and a scheduled failure with an operator pass.

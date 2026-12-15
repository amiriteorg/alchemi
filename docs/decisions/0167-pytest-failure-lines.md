# ADR 0167 — Locate failures across a pytest adoption comparison

## Context

The [full suite comparison](0166-pytest-adoption-suite.md) can prove that
the same number of failures masked a change in outcomes. Operators need
to know which failures to investigate first. A parameterized test can
have several identities at the same line.

## Decision

Accept `--pytest-failure-lines` only with the full adoption comparison.
Keep existing suite, discovery, approval and isolation requirements. Use
the same four full-suite guests. Existing commands omit these observations
and expose no additional paths. Never publish them to worker handoffs.

Within each guest sort the original node IDs after removing the exact
generated case. Assign positions starting at one. Reserve zero for the
generated case. Require the existing discovery digests, including the
retained collection, on both snapshots before returning any result.
Test IDs, parameter strings, exceptions and traces stay in the guest.

Use the first 32 failing positions in ascending order. Include a digest
of all failure assignments in the private repeat check, covering rows
beyond that limit. Keep the 4 KiB transport bound. Record the phase,
a fixed exception category and optional numeric coordinates. Resolve
only sorted tracked Python file slots on the host. Check one-based
definition and deepest matching frame lines against the committed
blob. A missing location preserves the failure. Multiple failed phases
give one ambiguous entry without a location.

When either snapshot exceeds the limit, compare only through the last
position known on both sides. Count the remaining failures separately
for each snapshot. Compare original cases by position, never by file,
category or line. Keep the generated case separate. A test that stops
failing could have been skipped. A repeated failure does not establish
the same cause. Project code can affect the pytest observations.

## Verification and rollback

Run the 0166 suites. Exercise changed identities on the same line,
dirty checkouts, invalid positions and line numbers, missing locations,
generated-case failures and truncated comparisons. Compare a private
run against independent test locations and the original receipt.
Inconsistent observations withhold the receipt. Complete comparisons
retain the original exit codes. Omit the new flag to restore the prior
output. Keep files containing paths private.

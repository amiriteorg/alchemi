# ADR 0196 — Rank investigations from pinned Python controls

## Context

A file can contain a recovered case, a persistent failure and a separate
resource problem. One action per file can hide these differences. A
developer with only pinned reports also needs a way to find the next
investigation without reading every observation.

## Decision

Expose read-only `alchemi_python_actions` alongside the [comparison
reader](0178-python-comparison-evidence.md) only with operator pins.
Revalidate all reports on every page, including each distinct Git input
and any hourly origin and commit binding. Refuse the entire page on a
mismatch. Neither tool grants execution. Keep `verifiedPatch` false.

Rank by the existing inbox priorities, then by affected cases and
stable pin order. Keep distinct reasons and reported line pairs for
each file and scope. A scope is the full file or a pytest range including
its full collection ID. Use the leading report's count and advice once.
List its ID first and link the other controls in that scope, including
ones with no advice. Never sum counts across controls. The mixed
`alchemi_next` queue uses this grouping for scoped cases and retains
one leading full-file action per file on a fresh matching handoff.

Only report a changed failure location when the repeated collections
agree, the sole failure persists by identity, and each side has one
location accounting for one failure. Both lines refer to the committed
test. A changed location can reflect a different path through the same
case. It cannot establish the cause or override either verdict.

Send at most five actions. Rebuild the ranking and bind the cursor to
the operation, commit, snapshot, ordered report digests and complete
ranking. A cursor selects a page and carries no authority. The original
reader remains available for full counts, controls and status.

## Verification and rollback

Run the ADR 0178 checks. Exercise overlapping and disjoint controls,
different collections, missing lines, exchanged failures, invalid pins,
rotating origins and expired cursors. Remove comparison pins to disable
both tools, or revert this change to retain the original reader.
No stored report format changes.

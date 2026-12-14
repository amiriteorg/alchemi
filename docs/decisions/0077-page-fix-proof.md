# ADR 0077 — Compare a proposed page fix with its original failure

## Decision

An agent can see two passing visits to a page even when the approved
baseline already passed. Give the operator a [single comparison
command](../../README.md#verify-a-proposed-page-fix) that can establish
what changed under the same plan. Keep ordinary render output and the
scheduled worker, SSH reader and MCP inbox contracts unchanged.

## Boundary

Require an explicit full candidate commit. The operator owns the
external plan and pins the failing commit, generator, files, browser
journeys and allowed web inputs as in [ADR 0075](0075-scheduled-pages.md).
Compare both complete recursive Git listings in order, including tree
entries. Require identical paths, modes and types. Only regular blobs
listed in `followFiles` may change. Require at least one such change.
An unrelated change, even to an unselected file or gitlink, rejects
the comparison before execution. Both listings must be UTF-8 and fit
the 16 MiB per-listing limit. History and working tree edits are
irrelevant to this snapshot comparison.

Use the same pinned images and [isolated renderer](0073-generated-pages.md)
for both snapshots. Each side must produce identical bytes twice and
repeat all browser outcomes. Recheck the plan bytes after each side.
Keep the measurements even when a blocker masks a missing transition,
persistence or budget sample. Such a comparison stays incomplete.

## Evidence

The opt-in v1 report contains `version`, `changedFiles`, `outcome`
and two complete v1 render reports named `baseline` and `candidate`.
Apply the following rules in order.

1. Missing or unstable observations give `incomplete`.
2. Identical page digests give `unchangedPage`. Timing variation on
   identical output cannot establish a fix.
3. A passing original gives `baselinePassed`.
4. A candidate with a repeated failure gives `candidateFailed` and exit 1.
5. Remaining review findings give `reviewRequired`, even when they
   predate the change.
6. Only a reproduced failure followed by clean passes across all
   selected journeys gives `journeysVerified` and exit 0.

Other outcomes and errors exit 2. Invalid inputs and generation errors
can prevent report creation. No source, HTML, patch or guest logs are
included. No ref or report pin is changed. Keep human review, project
builds, native tests, raw source checks and patch delivery independent.
The comparison cannot establish causality for individual edits or
coverage of other states. Never promote it to a verified patch.

Run the ADR 0075 suites, including live fixture comparisons with a
dirty checkout, a still failing page, changed inputs that produce
identical output, remaining warnings and blocked assets. Roll back by
omitting the flag. There is no migration or additional dependency.

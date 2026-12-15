# ADR 0187 — Reproduce a committed pull request for a coding agent

## Context

The [hourly PR brief](0080-pr-inbox.md) contains at most twelve tasks.
The [inventory](0173-agent-inventory.md) includes older findings and
can omit issues specific to a change, such as a removed test. An
agent needs the complete comparison and a way to find the affected
tests without asking for GitHub credentials or running project code.

## CLI

Add `--target` to `inventory --head`. Require two full lowercase local
commit IDs and exclude `--working`. Preserve the original head inventory
and add `comparison` to the version 1 object. The first pass applies
head policy to the head alone. The comparison resolves one merge base
and applies its policy to both snapshots, just like the static CI diff.
Each pass records its own input snapshot ID. A change to the rules can
affect which files each pass selects.

Return the comparison exit code, 0 for no new findings or 1 for review
or blockers. Require two complete static reviews. Missing history,
multiple merge bases, a head already in the target history, syntax
errors and invalid or excessive input fail with exit 2 and no JSON.
Keep at most 10,000 locations per pass and 2 MiB in total.

Alongside the target, base, verdict, snapshot, behavior and new
locations, return the original `impact` lists and `growth`.
Reuse [CI measurements](0185-ci-growth.md) without a threshold.
Sort positive changes by bytes outside test import paths and then
source growth. `hasReach` says whether either snapshot has modules
eligible for import analysis. Each path still has a nullable
`reachedByTest`. Limit [indirect Python references](0186-growth-test-hints.md)
to 1 MiB within the combined result. A failed or oversized search
sets `references` to null. No growth result changes the diff verdict.

## Agent connection

Require `--pr-review` and an [hourly PR scope](0169-hourly-agent-setup.md)
at startup. Probe the actual MCP response before emitting settings.
Read the brief before and after each local comparison. Recheck the
origin, PR and repository IDs, optional target pin, local ancestry
and age. Compare both verdicts, counts, blocker counts, head, target,
merge base and the worker's task sample using local fixed advice.
Reject missing history or inconsistent results. The brief is unsigned
and cannot authenticate a producer or prove the live remote tips.

The caller selects only a section and an optional cursor. Every page
includes totals, the reviewed identities, `behavior: "unverified"` and
`verifiedPatch: false`. Use null for an unavailable import analysis
total and for withheld file names. Growth rows include counts and
the first displayable reference of each kind when available. Use the
private CLI result for additional sites. Import paths and file size
are observations. Validate behavior through separate isolated runs.

Bind continuation offsets to the section, repository, PR, generation
and complete recomputed result. Return up to 20 detailed entries or
100 file names. No cross-request cache, forge calls, checkout writes,
test runs, posting permissions or merge decisions are introduced.

## Verification and rollback

Run the CLI review, CI, GitHub review, organization runtime and MCP
suites. Compare the output with independently generated CI artifacts
on the same commits. Check diverged histories, dirty worktrees, stale
or replaced briefs, cross-section cursors, missing targets and
malformed locations. Remove `--pr-review` from client arguments before
rolling back. Existing inventories, workers and briefs need no migration.

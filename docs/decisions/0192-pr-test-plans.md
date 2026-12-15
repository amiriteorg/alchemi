# ADR 0192 — Compare candidate tests across a pull request

## Problem

The review impact list uses a smaller set of files than the test graph.
A Swift-only change can have an empty list even when the author edited
an XCTest file. Growth alone misses equal-size edits and deletions.
Reviewers also need the earlier graph to see removed tests.

## Committed plans

Add `--target REV` to [test-plan](0092-test-plan.md). It requires
`--head REV` and excludes explicit focus paths. Require a single merge
base and reject a head already in the target history. Use the same
source selection and identity as a manual plan. Parse each snapshot
independently, even when no path can be assigned. Read local Git blobs
only. Recheck both revisions and the merge base before output.

The v1 `changedTestPlan` result includes `targetCommit`, `baseCommit`,
`headCommit`, `changes`, `before` and `after`. The two nested v1 plans
identify their own commits and snapshots. List changed graph inputs in
path order, comparing source bytes. Treat a rename as a removal and
an addition. Exclude permission-only edits and files outside the graph.
Mark supported metadata and TypeScript declarations with
`traceable: false`. These files may change graph resolution but cannot
serve as focus paths. This mode does not estimate the full impact
of a manifest change on otherwise unchanged sources.

Focus each traceable change wherever it exists. Keep changed tests
even when they have no assignment. An empty plan is valid when no
traceable inputs changed on that side. A different nearest test can
reflect a tie or a shorter route. An unlinked path can reflect missing
graph support. Neither observation establishes lost coverage. No
review verdict, execution selection or test result changes.

Limit the union to 256 changed inputs and 64 KiB of path names. Keep
the existing snapshot and per-graph limits. Bound the combined output
to 1 MiB and buffer it until all checks pass. Exit 0 for a complete
static comparison and 2 without JSON for unsupported or incomplete input.

## Swift products

The Swift parser can read a multiplication involving a local named
`each` as a broken parameter pack. Extend the single private retry from
[ADR 0088](0088-swift-context.md) to a malformed pack of at most 128
bytes consisting of two or three `each` factors separated by spaced
multiplication operators. Count every token toward the existing limit.
Check the original byte ranges on a clean retry. Require each token to
be an identifier in a product and an earlier local in the same block
or the block containing its local function. This checks syntax and
scope, leaving name resolution and compilation unverified. A clean
first parse stays unchanged. Earlier failures left no successful
index rows to migrate.

## Agent connection and verification

With [PR replay](0187-agent-pr-review.md), expose
`alchemi_pr_test_plan` with no arguments. Reproduce the review first.
Require the same current brief and scope around both reads and compare
all three commits. Validate the ordered changes, complete assignments,
path safety and step continuity for both plans. Reject unsafe paths
instead of omitting nodes. Keep the existing review available if
planning fails. A local brief cannot prove current remote tips.

Run the 0088, 0092 and 0187 suites. Type-check the fixed Swift fixtures
only on the host. Compare the nested plans to independent explicit
focus calls. Cover target-only commits, dirty files, removed tests,
malformed inputs, oversized changes, tampered plans and rotated briefs.
Roll back the CLI option and MCP tool together. Existing callers,
worker settings and stored reports require no migration. Use a fresh
cache when reproducing a parser rollback.

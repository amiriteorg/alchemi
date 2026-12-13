# 0021. Challenge tests at imported review locations

Accepted

## Context

The [review importer](0017-review-inputs.md) groups reports at shared lines.
The [mutation engine](0008-test-challenges.md) ordinarily cycles through files.
A small sample can miss every operator a reviewer flagged. In the
[pricing fixture](../../fixtures/review-pricing), the first operator is
already tested. The reviewed discount boundary is the third operator.

## Decision

Allow `challenge` and `strengthen` to select the same local SARIF and GitHub
exports as `audit`. The operator chooses this scope explicitly. The Rust CLI
uses the common importer to validate file bytes, revisions, ranges and any
supplied review ID. It checks the original project snapshot and review inputs
again before rendering evidence or returning a test patch. The review ID stays
separate from the executable snapshot ID. Neither review text nor suggestions
supply code, requirements or expected results.

1. Restrict selection to implementation files in the chosen runtime. Partition
   each file at the start and just past the end of each inclusive review range.
   Count eligible operators from syntax trees. Keep at most the sample limit
   per segment, since every operator in it has the same review membership.
2. Visit ranges in order of their last eligible segment. If an earlier pick
   already covers a range, reuse it. Otherwise pick the first operator in its
   last eligible segment. Moving a pick to this segment preserves overlap with
   any later range it could cover. Fill remaining slots by cycling through
   ranges in deterministic source order, skipping duplicate sites.
3. Apply the existing sandbox, baseline and repeatability rules. Each location
   records its own eligible count and indexes into the shared trial list.
   Missing baselines, no locations, unsampled ranges and inconclusive trials
   prevent a complete verdict. Preserve any individual observations.
4. For [regression tests](0014-regression-tests.md), reconstruct the sample
   from the original ranges on each run. Require identical review evidence
   before and after, including trial membership. Retain all assertion controls.
   A generated test file is never a mutation target.

The new MCP mode requires `--enable-review-challenges`, fixed imports and the
existing sandbox and independent contract settings. An agent supplies both
IDs from the latest eligible audit. The server checks normalized location
identities including duplicates, trial membership, counts, witness IDs and
the suite against that audit. It refuses to start this mode with ordinary
challenges, comparisons or repairs. Test generation requires separate
`--enable-strengthening` permission. An audit whose only blockers are imported
SARIF findings still permits test analysis when all examples and checks pass.
The blockers retain their priority and the audit remains failed.

## Limits and rollback

A sampled operator might have no relationship to the reviewer's concern.
A gap proves the project tests missed a repeated change in an independent
example. Detection only shows that the tests failed twice. Neither finding
establishes line coverage, reviewer accuracy, SARIF freshness or a product fix.
A range with no supported operator needs manual review. There is no fallback
to nearby code. At most 200 locations, 16 CLI trials and three MCP trials are
supported. Regenerate reports on changed checkouts.

This adds optional version 1 fields and an opt-in mode. Keep import flags off
`challenge` and `strengthen` and omit `--enable-review-challenges` to restore
ordinary sampling. Existing audit clients may ignore the added `endLine` on
imported issues. Run `make check-review-challenge` to verify the workflow.

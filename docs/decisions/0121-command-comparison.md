# 0121. Check a focused command correction against its original examples

## Decision

Use an optional candidate commit with the [command test](0119-command-tests.md).
Read the operator contract once. Use its exact bytes, fixed image, arguments,
fixture contents and expected streams for both commits. Modules with an
explicit commit stay frozen. Both sides use the existing single-run
snapshot algorithm. The outer fingerprint covers a version tag and the
two ordered snapshot IDs. Existing single-commit plans remain valid.

Reuse the [page comparison](0077-page-fix-proof.md) tree check. Require
at least one regular blob change at an entry or head-relative module source
path. A guest alias grants no additional permission. Compare every tracked
path and mode, including directories and gitlinks. Reject additions,
deletions, renames, permission changes and other edits before execution.
The candidate may be a separate branch. The proof compares final trees.

## Interpreting evidence

One plan starts zero guests. Execution starts four guests per case, at
most 64. Each pair independently requires two matching observations.
Report resolved, regressed, still failing and unverified IDs separately.
Keep cases passing on both sides in the detailed reports. Missing or
inconsistent evidence takes priority over an aggregate failure, while
the per-case lists preserve any repeatable failures. A new failure
takes precedence over an unresolved one. Passing examples on both
sides cannot demonstrate a correction.

A comparison covers only the supplied examples. It cannot establish
intent, rule out hard-coded answers or verify untested behavior. It makes
no checkout edits and leaves verifiedPatch false.

## Agent reads

Attach the original, externally pinned comparison JSON to a
[scheduled command result](0120-scheduled-commands.md). Keep the file
outside the checkout. Require its original snapshot and public observations
to match the approved plan and current receipt, including mismatch fields.
The report omits output hashes, so this cannot establish identical private
failure text across separate runs. Require the candidate to have distinct
commit and snapshot IDs and identical image, ordered case IDs and input
names. Recompute the outer fingerprint, transitions and outcome.

The operator controls the artifact and digest. The reader does not possess
the examples, inspect the candidate tree or authenticate remote execution.
The candidate may be absent from the agent checkout. Always label the
candidate commit separately from the reviewed head and working changes.
Withhold candidate advice when the receipt or comparison is invalid.
An invalid comparison must not suppress a valid original failure.

## Verification and rollback

Run the 0119 and 0120 suites, enabling ALCHEMI_COMMAND_MCP=1 for the live
stdio comparison, and the page and page-fix checks. Test a new failure
alongside a recovery, unrelated and mode changes, baseline success, missing
observations, receipt drift and invalid artifacts. Remove the comparison
arguments and omit --candidate to return to the single-command workflow.

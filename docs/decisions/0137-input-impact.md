# 0137. Compare two reviewed versions of a single test input

## Problem

A changed pin stops the scheduled suite. A failing test on a new commit
could reflect changed assertions, Python code, an input or a missing tool.
Comparing failure totals alone can hide a recovery and a new regression.

## Decision

Add an operator-only CLI experiment after [static input review](0131-test-input-review.md).
Require an ordinary manifest-backed Docker diagnostic report, an external
trusted digest, both local commits, the reviewed current snapshot, the
exact original image and the operator socket. Pin one replacement by
path and SHA-256. Accept only an existing fixture or shell source with
different bytes. Reuse the runner's role, Git mode, path and size checks
at both revisions. Reject drift in any other pin. Image tools always
retain their original approvals. No diagnostic can supply an input.

Reconstruct the original selection and require exact replay of the report
on its own Git commit with repeated observations for every file. Stable
failures and skips can be useful evidence. Use the same current Python
snapshot for both comparison runs, including the current versions of
all selected tests. Allow explicit additional test files within the
approved Python paths and normal count limits. Keep the candidate missing
input inventory, runner settings and interpreter identical. Swap the
reviewed input in memory. Treat shell inputs as code during review.
Guest mount and execution restrictions stay unchanged.

Repeat each file twice in fresh guests for each group. Reuse the private
[case comparison](0103-fixture-comparisons.md) with its checks for stable
collection, minimum counts, failed identities and identical skip sets.
Omit transitions when nothing ran. Unstable observations become null.
Keep other files visible. Any skips, unavailable comparisons or unverified
runs take precedence over failures. A failure in any group prevents a
pass, even after a recovery. No result attests overall project behavior.

## Output and rollback

Recheck commit and report pins before emission. Bind the comparison ID to
the approved report, new commit, replacement, ordered test paths and both
selection IDs. Return per-file counts by ordinal within the approval or
additional arguments. Keep case identities, paths, replacement digests,
code and raw diagnostics out of JSON. Digests may be guessable. Keep
reports private. Never update a selection report or enable execution
via MCP. The tool measures an observed difference under the same test
harness. Tests can inspect their environment and influence their results.

Run the 0131 and 0133 suites including `make check-python` and
`make check-mcp`. Test exchanged failures, added tests, changed skips,
entirely skipped files, multiple changed pins, approval mismatch and
dirty checkouts. Existing command contracts stay unchanged. Omit the
experiment to roll back. Adopting new inputs requires a separate approval.

# ADR 0188 — Check for incomplete Python collections

A function that builds a list can return a plausible prefix. An assertion
that the result is nonempty will miss that mistake. There are two separate
questions. Can an exception silently skip an item? Would the selected
tests catch a shortened result?

## Review

Report `quality.partial-collection` at a standalone `items.append(value)`
inside a loop when it is the sole statement of a try block with one
pass-only broad handler. Accept bare handlers, `Exception` and
`BaseException`. Keep the existing review priority. This replaces
`quality.empty-catch` for that handler. Compare snapshots with the same
engine version because the rule and line change the finding identity.

Look for a local empty list literal immediately before a function-level
for loop. Allow nested loops, conditionals and try blocks up to 24 ancestors.
Accept simple loop variables and flat tuples of up to 16 identifiers distinct
from the accumulator. Exclude attribute chains, starred arguments and
ambiguous calls. This syntax check cannot resolve aliases, later
reassignments or intended filtering. Check the caller's expectations with a
failing item between two valid items before deciding whether to change code.

## Challenge

The operator may select one eligible standalone append in a pinned Python
contract module with `--first-append-only --at FILE:LINE`. A handler is
optional. Replace the callable in memory with a conditional that uses the
original method for an empty list and a one-argument no-op otherwise.
This preserves argument evaluation. It skips only that site while the
list is nonempty. Other appends, clears and side effects can affect the
result. This experiment does not simulate any specific exception.

Use `mutation/first-append/v1` for this operator. Preserve ordinary sampling,
limits and IDs. Require the [same two independent controls](0133-selected-challenges.md).
No repeated wrong answer means no gap. Rerun the same selector and ID
when proving a regression test or checking adoption.

The batch plan accepts `firstAppendOnly: true` only with a line and
`limit: 1`. Require a single `firstOnly` trial for this plan and reject it
for ordinary plans. The inbox and MCP validate counts, derive advice
locally and keep patches outside agent handoffs. Existing execution and
proposal permissions still apply.

## Verification and rollback

Run adapter tests, CLI test_challenge tests, `make check-python`,
`make check-github-org-runtime` and `make check-mcp`. Check a weak test,
an exact assertion and a one-item example. Verify the private proposal
and both agent paths. Remove the challenge entry from affected plans
and review the updated digest before rolling back readers and the CLI
together. Retain the prior evidence with its producing version.

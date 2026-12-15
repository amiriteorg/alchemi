# ADR 0150 — Verify a committed Python regression test

## Decision

An operator reviewing a [private proposal](0145-autopilot-regressions.md)
can check a local commit before approving a new scheduled test report.
Use the [original proof](0136-selected-regression.md) arguments plus
`--adopted-head` and `--diff-id` together. Existing invocations keep their
output. Only a handoff with a matching proposal recommends this check.

Require full local commit IDs and a single parent equal to the original
commit. Compare the entire root tree, including object IDs of subtrees,
modes and entries outside the Python snapshot. Permit one new regular
file with mode 100644 and a generated name at the root. Reject blobs
over 64 KiB, CR characters, missing final LF and mismatched canonical
diff IDs. Repeat the commit and diff checks before returning results.
The checkout and index never supply test bytes.

Reproduce the original gap from the pinned report and contract. Regenerate
the proposed test and require both the same diff ID and the exact committed
snapshot after adding it. This rejects an edited assertion even if someone
supplies its matching digest. Use the same isolated proof as generation.
Preserve the original collection and contract outcomes. Require the new
test to pass on unchanged code and fail at the generated assertion on the
mutation. Reverse the assertion and require both outcomes to reverse.
Repeat each control in two fresh guests.

## Evidence and limits

Keep the top-level commit and snapshot tied to the original gap.
On success add `adoption` with the child commit, child snapshot, counts
before and after adding one test, and the original and mutation outcomes.
Use JSON only, `verifiedPatch: false` and `behavior: "unverified"`. Exit 2
without a receipt on incomplete checks. Never return the example or patch.

This proves detection for one mutation with explicit file selection.
Normal discovery and broader behavior require separate checks. No edits,
approval changes, new scheduled inputs or automatic gap closure follow.

## Verification and rollback

Run the [proposal suites](0145-autopilot-regressions.md), the CLI
`test_challenge` tests, `make check-python check-mcp check-github-org-runtime`
and a private replay with an independently expanded selection. Check
unrelated changes, modes, line endings, an altered assertion with a new
digest and missing proof in the agent handoff. To roll back, omit both
flags and use a freshly reviewed selection with `test-challenge`.

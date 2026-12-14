# ADR 0108 — Count test case changes against the same assertions

## Context

A file can still fail after a partial fix. Comparing totals cannot tell
whether other cases regressed. Test names can contain private values,
and changes to assertions can hide broken behavior.

## Decision

Add optional `--compare-cases` to [original replay](0101-selected-original-tests.md).
Keep ordinary reports, selection IDs and execution counts unchanged by
default. Require both committed revisions, snapshot IDs and diagnostics.
Use the same image, Python scope and pins throughout. Fixture comparisons
remain separate.

Run the candidate twice and reproduce the approved control twice.
When recognized test inputs change, also run the candidate twice with
the approved test sources restored. Compare the control only with this
restored group, or with the ordinary candidate if no restoration was
needed. Preserve the verdict checks on the actual candidate tests.
The operator authorizes execution on both revisions.

Use the private position protocol and limits from
[fixture comparisons](0103-fixture-comparisons.md). Bind the new guest
mode after any restored source digest. Retain the ordinary control scope
ID so the agent can match the original approval. Bind the combined
selection to a separate replay domain, the candidate, control and
optional restored selection IDs, base commit and base snapshot.

Report `testReplay.caseChanges` in test file order. Each entry counts
failures removed, introduced and retained. Withhold counts for an
incomplete or unstable comparison, collection mismatch, changed skipped
identities, inconsistent failure identities or insufficient collection.
An unavailable comparison or any skips leave the gate unverified.
Never expose test names or positions. Project code can affect the
in-process test framework. This is diagnostic evidence only.

## Agents and scheduled checks

Enable the mode with `--test-compare-cases` on a runtime-enabled MCP
server or `--compare-cases` on the scheduled selection job. Both include
original replay. Require the complete approved selection. Check the
control observations against the ordinary approval and reject unexpected
modes, inconsistent group structure, invalid arithmetic and changed
approvals. The CLI alone sees the private identities. The agent receives
`caseChange` per file. Rank new failures ahead of recoveries. A failure
line histogram cannot identify which cases changed.

## Verification and rollback

Run the 0107 and 0104 suites. In particular run `make check-python`
with both Python images and `make check-mcp`. Exercise exchanged failures,
changed skipped identities, a weakened assertion, an unchanged test
selection, an invalid control and malformed transition evidence.
Upgrade the CLI, MCP server and job together. To roll back, remove the
new flags and regenerate scheduled receipts with the earlier tools.

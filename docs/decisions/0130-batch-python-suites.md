# ADR 0130 — Run approved Python suites alongside contracts

## Decision

Keep the [contract batch](0125-contract-batch.md) and each project's
approved Python selection independent. Require both the operator's
`--py-suites` flag and one or more explicit version 1 project
`selection` objects. Accept exactly an absolute `report` path, its
`sha256` and an immutable Docker `image`. Reuse the approved compact
report, private file checks, image binding and one MiB report limit.
Neither project code nor static findings can choose the suite.

Run the existing [scheduled selection](0100-scheduled-selections.md)
for the reviewed commit with [original replay](0101-selected-original-tests.md)
enabled. Keep both snapshots and the full test selection. Retain the
existing guest limits, fixture pins, independent controls and repeated
observations. The operator permits the selected project tests to run
in offline guests. Keep all sockets and approvals out of the static
worker. Never regenerate approvals during a batch.

## Evidence

After confirming the current project identity, tip and brief, publish
the validated scheduled receipt as `selected/NAME.json` with its exact
compact encoding, including the final newline. The limit is two MiB.
The batch row's optional `selection` contains the separate behavior,
approval and receipt digests, selected file count and changed test
file count. Mirror this receipt in the matching private handoff only.
It can include test and input paths, hashes and diagnostics. Do not
export the approval itself, fixture contents, test output or commands.

An unavailable selection yields unverified behavior without a receipt.
If execution could not produce a report, compare only operator-pinned
fixture, shell source and image tool paths in the two commits. Report
the number of changes, total pins and approved commit when a difference
is observed. A Git change can include a mode change. It does not prove
the cause of a failed run. Never infer new pins from this diagnostic.

The updated single-project reader recognizes a scoped selection. The
multi-project queue uses `--py-suites` with local heads, directory and
tests. It checks the digest and scope and counts repeated observations
once per case. Current counts exclude original replay. An original
failure remains visible even when the edited suite is green. Use the
MCP scheduled reader with the separate approval for deeper validation
against both Git commits. Only consume trusted operator exports.

Missing or unverified evidence takes precedence and yields 2. Otherwise
a failed contract or suite yields 1 for the batch and 3 for the queue.
Static blockers also yield 1 for the batch. Independent evidence and
failure actions survive incomplete supplemental evidence. No status
implies full coverage or a verified patch. Upgrade readers before
enabling this mode. Older aggregate readers can omit suite outcomes.

## Verification and rollback

Run the ADR 0100 and 0129 checks with both Node and Python images.
Exercise contract and suite failures independently, weakened tests,
changed fixtures, unavailable approvals, altered receipts and recovery.
Compare the queue, handoff and scheduled MCP views. To roll back, restore
the previous pinned plan and remove the flag from both operator commands.

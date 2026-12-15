# ADR 0145 — Propose a regression test for the first missed mutation

## Decision

A worker with a [private challenge](0134-agent-challenges.md) can prove
one additional test per project. Require `--py-regressions` on the batch
and `"regression": true` on each participating project in the approved
plan. Require the existing selection, challenge and exact commit pins.
Reject unused flags and unknown plan fields before discovery. Leave all
other projects and existing invocations unchanged.

Use the first gap in sample order. In the same disposable Git object
store, run [test-strengthen](0136-selected-regression.md) with the same
operator arguments and the mutation ID. The new explicit output format
`bundle` returns the proof and patch together so the operator does not
need a second run to obtain the exact bytes that passed. Keep the
default JSON free of examples. Allow 15 minutes for this additional
job. A failed or inconclusive proof leaves the gap intact and makes
the batch incomplete. No gap means no generation.

## Privacy and evidence

Before publishing, check the commitment to the patch bytes, the single
new file header and added lines, the challenge and both approvals.
Require the same mutation, first witness, mismatch count, image, snapshot,
selection and original file count. Require all four repeated control
outcomes and preservation of the original collection. Keep the existing
branch, repository ID and freshness checks before publication.

Write only the diff to the private operator directory
`private-patches/NAME.patch` with mode 0600. It may contain private
arguments. Only the proof in `regressions/NAME.json` is eligible for
project handoffs. Bind it to the challenge via a receipt SHA-256 and
the diff ID. Readers verify both the evidence and its relationship
to the challenge. They never need the patch or a runtime. Publish
only the generated filename, assertion line, mutation ID, diff ID,
witness position and repeat count to agents. Missing or inconsistent
proof warns without removing a valid gap. Missing or inconsistent
challenge controls still withhold the challenge and proposal together.

The worker and operator directory are trusted. A digest cannot authenticate
a replacement directory. A test proposal does not change the result of
the original challenge, establish a product defect, verify the current
working tree or authorize edits. Agents must review discovery, examples
and the exact diff with the operator and recheck after adoption.

## Verification and rollback

Run the 0134, 0136 and 0144 suites with real guests. Exercise missing and
duplicate opt-ins, passing and missed mutations, collection interference,
altered receipts, private output and existing handoffs. Upgrade readers
before enabling this feature. Older clients can reject the optional
challenge metadata. To roll back, remove both opt-ins, review and pin the
new plan digest and generate a fresh batch. Keep previous private patches
under the operator's retention policy.

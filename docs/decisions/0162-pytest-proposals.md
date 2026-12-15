# ADR 0162 — Check pytest discovery before offering a regression test

## Decision

A regression can catch a mutation during explicit replay and still be
missing from the project's default test collection. Let operators make
discovery a condition of receiving a proposal. Keep existing generation
and [adoption](0150-test-adoption.md) commands unchanged.

Accept `test-strengthen --check-proposal-discovery` for JSON or private
bundle output from an approved pytest selection. Reject patch-only output
and adoption arguments. Keep the existing mutation, assertion, inverted
assertion and original selection proofs. Stage the generated file only in
memory and reuse the [discovery checks](0159-pytest-discovery.md). Use the
original commit for the entire tree. Require the destination to remain
vacant and recheck all operator pins after discovery.

Collection imports code, configuration and hooks beyond the selected
files. The operator must review the tracked tree. Use the same offline
Docker isolation, image, limits and guest program as adoption. For each
of the original, proposed and mutated trees use two fresh guests. Preserve
every original node ID. Require exactly one additional case in both
expanded collections. Run only that new case in the discovery phase.
Require a pass on the proposal and a failure on the mutation at the
generated assertion. No other test result follows from collection.

## Worker and readers

Opt in through both `regression.pytestDiscovery: true` in the pinned
project plan and `--py-proposal-discovery` on the worker. Reject an unused
worker permission or an unapproved project request. The
[existing challenge gates](0145-autopilot-regressions.md) still require
the exact approved head, contract and selection. Preserve the existing
worker time budget. Do not retry with weaker options.

Add `pytestDiscovery` to the proof only on success. Use the same fields
as the adoption receipt. Bind its presence to a flag on the proven
regression pin and to the digest of the complete proof. Readers require
the expected framework, counts, distinct digests, controls and attempt
count. The worker establishes the identity comparison. Agent summaries
omit the two collection digests. The contract, example values, test IDs,
project output and patch stay out of agent handoffs.

A missing or invalid proof withholds the proposal and preserves the gap.
The worker exits 2 on incomplete proof. A successful proposal still leaves
the observed gap open. The operator reviews the test before adoption and
verifies the actual commit and CI command separately.

## Verification and rollback

Run the 0159 suites with pytest, including the scheduled worker, offline
inbox and MCP. Test an undiscovered root proposal and a discovered sibling
against the same commit, a dirty configuration, altered receipts and
mismatched grants. Compare the successful proposal with discovery on an
exact test-only child. To revert, remove both opt-ins, review the new plan
digest and regenerate handoffs before rolling back readers.

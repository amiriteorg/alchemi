# ADR 0147 — Compare one prior input in a passing integration

## Context

A scheduled suite can be blocked by a changed pin. Its old image may
also lack a tool required for the new tests. The [existing input impact
command](0137-input-impact.md) faithfully preserves that environment.
To determine whether the new tests exercise the change in a fully
provisioned environment, hold the passing integration fixed and swap
only the input under review.

## CLI contract

Add paired options `--input-from` and `--prior-input PATH=SHA256` to
`run-tests`. Require Docker, a current manifest, one test file, diagnostics
with failure lines, two different full commits and the current snapshot
ID. Prohibit original test replay and extra fixture probes. Require both
hashes to match the corresponding Git blobs and the bytes to differ.
Accept only an existing fixture or shell source in the same role.
Validate modes, size and content on both sides. Check out neither tree.
Read only the named blob from the source commit. The operator must review
its history and contents. A full ID does not establish ancestry.

Use the current manifest and Python snapshot for both pairs of fresh
guests, replacing the one pin and its staged bytes in memory. Keep the
image and any explicit helper permissions fixed. Require two current
passes and a repeated observation on the same collection with the
prior input. Suppress mismatched or unavailable results. The separate
v1 `inputControl` record contains the current selection ID, both commits,
snapshot ID, input role and a single result with its selection ID and
repeated diagnostics. Omit input names, hashes, case identities, missing
input details and advice. Keep the report private. The result status
determines exit 0 for passed, 1 for failed and 2 for unverified. A rejected
comparison exits 2 without a record. Overall behavior stays unverified.

## Worker and readers

Extend [one-setting comparisons](0146-integration-isolation.md) by at
most one trial per project, eight total. Require the exact prior file,
source commit and digest in the operator batch plan as well as a matching
`--py-prior-input` switch. Never infer them from scheduled results or a
Git diff. Use a separate fetch for this comparison so an unavailable
commit preserves other measurements. Allow one minute to replan and
six minutes for the paired CLI call. Match the reference ID, test,
snapshot, both commits, role, suite, counts and exit status before
publishing. A missing trial leaves the batch incomplete.

The summary and receipt must agree on the source commit and factor.
Agents get the role, revision and bounded observations without the
private input, worker privileges or plan. No comparison changes a
scheduled approval, upgrades the primary verdict or proves a repair.
A prior input may be unrelated to a scheduled mismatch on the same
commit. Only the operator can confirm that relationship.

## Compatibility and rollback

Existing plans and regular selection reports are unchanged. Upgrade
the CLI, worker and both readers together before opting in. Older
readers may withhold the new diagnostics. Remove the setting and switch,
remove isolation if empty, pin the revised batch and rerun to roll back.
No persistent data migration or new dependency is required.

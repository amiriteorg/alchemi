# ADR 0168 — Check the default pytest suite before releasing a proposal

## Why

[Discovery](0162-pytest-proposals.md) filters out the original test
bodies. Adding a test can disrupt another case even when the new test
detects the mutation. Agents need to see this before asking an operator
to apply a patch. A stable number of failures can also mask a regression.

## Decision

Allow `test-strengthen --check-proposal-discovery --check-proposal-suite`
for pinned pytest proposals. This extends [0166](0166-pytest-adoption-suite.md)
to in-memory proposals under a separate grant. Keep adoption verification
and private failure locations separate. Retain all discovery, mutation,
inversion and selection checks. Reuse the same isolated runner, comparison
and deadlines. Run the full suite twice on the approved tree and twice
with just the proposed test added. Never run the full suite on the mutant.

A complete proof includes the same aggregate `pytestSuite` as an adoption
without locations. Reject patch-only output. In bundle mode emit the
patch only when every case passed and original phase outcomes match.
Otherwise return only the proof with `verifiedPatch` false. A repeatable
failure on the expanded suite exits 1. All other nonpasses exit 2.
Inconsistent evidence returns no proof. A skipped case cannot establish
a pass. Project code and hooks can affect these observations.

## Worker and readers

Require the pinned project to set both `regression.pytestDiscovery` and
`regression.pytestSuite` to true. Require both `--py-proposal-discovery`
and `--py-proposal-suite` on the worker. Reject unused grants and never
retry under weaker settings. Preserve the existing overall time budget.
The operator must review the entire tracked tree for execution.

Bind the verdict to the process exit and the receipt digest. Record
`proven` for a passing comparison after checking the add-only envelope
and patch fingerprint. Record `withheld` for a complete failed or
unverified comparison without a patch. Its diff ID identifies the CLI
candidate and cannot prove possession of any patch bytes. Retain the
original gap in every case. The gap keeps the batch at exit 1 even
when a patch is available. Unverified results take precedence at exit 2.

Both readers validate the two collections, count arithmetic, control
results, patch eligibility and pinned verdict. Only the CLI has access
to the per-case comparisons. No private locations, logs, identities or
patch bytes go into handoffs. Missing proof keeps the gap visible.

## Verification and rollback

Run the 0166 suites. Exercise passing, failing and skipped projects
through both readers. Tamper with the proof and recompute its digest.
Compare a withheld bundle with the actual test-only child. Upgrade
readers, worker and CLI before granting execution. For rollback remove
both suite opt-ins, pin the revised plan and refresh affected handoffs
before downgrading readers. Existing discovery-only output is unchanged.

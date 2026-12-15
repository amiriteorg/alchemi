# ADR 0166 — Compare default pytest outcomes after adoption

## Context

[Discovery](0159-pytest-discovery.md) confirms the generated test runs
and detects the mutation. It deliberately filters out other test bodies.
In one project, the selected tests passed while a broader run contained
both failures and skips. Counting failures cannot establish whether the
same tests failed before and after adding a file.

## Decision

Allow `test-strengthen --verify-pytest-suite` only with
`--verify-pytest-discovery`. Keep the exact test-only child, regenerated
assertion, contract checks, selected tests and all three discovery
controls. Require an approved pytest selection. Full execution is a
local operator decision. Proposals, workers and MCP cannot request it.

After discovery, reconstruct the tracked parent from Git and add only
the verified test in memory for the child. Run each in two fresh Docker
guests under the pinned image with no path arguments. Preserve the
discovery file limits, import root, plugin policy and isolation. Use a
fixed guest argument for full execution with a 120-second alarm,
126-second host deadline and 4 KiB reply limit. No helper execution
profile or automatic retries. Never run the whole suite on the mutant.

Require exactly the discovered IDs and one complete phase sequence per
case. A skipped or failed setup omits the call. Always require teardown.
Check pytest's exit status against observed failures. Failures take
precedence over skips. Report expected failures and non-strict unexpected
passes separately. Hash the sorted original identities together with
phase outcomes and expected-failure markers inside each guest. Compare
the generated case separately. Withhold identities, phase digests, raw
logs, assertion text and patch bytes from output. Project hooks can
influence guest observations. These checks cover one pinned environment.

## Evidence and gate

Emit `adoption.pytestSuite` only when both pairs repeat and agree with
discovery. Its counts include the new case on the child. The discovery
field `otherTestsExecuted` remains scoped to the discovery phase alone.
Repeated child failures return 1 even if all were present on the parent.
Return 0 only for all passes with preserved original outcomes. Other
complete comparisons return 2 with evidence. Missing or inconsistent
observations return 2 without a receipt. Keep `verifiedPatch` false and
project behavior unverified. No edits, publishing or schedule updates.

## Checks and rollback

Run the 0159 suites. Test the existing discovery command against a
failing unselected case. Opt into the full comparison and exchange
failure identities without changing totals. Test skipped, expected
failure, unexpected pass, damaged and missing outcomes. Check the
container flags and replay a private example with a pinned selection.
Omit the full-suite flag to restore discovery-only behavior.

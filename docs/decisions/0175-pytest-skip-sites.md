# ADR 0175 — Locate shared pytest skips after test adoption

## Motivation

A default suite can skip hundreds of cases. Some may depend on the
same fixture. A count alone cannot direct the project agent to the
setup or test code to inspect.

## Decision

Allow `test-strengthen --pytest-skip-sites` only for a local
[full adoption comparison](0166-pytest-adoption-suite.md). Keep the
exact approved parent, regenerated test-only child, discovery controls
and two full runs per snapshot. This option adds no executions.
Keep proposal generation, MCP, the worker and default receipts
unchanged. Select at most one of this option and
[private failure locations](0167-pytest-failure-lines.md) to retain
the existing 4 KiB guest reply limit.

Only ordinary skips enter the groups. Failed cases, expected failures
and unexpected passes retain their separate suite outcomes. For each
skipped case use the phase and the deepest traceback frame matching
a tracked Python path. This can point to shared setup outside the test
file. Without a matching frame, accept the recorded test definition
when it belongs to the collected file. Mark the origin unknown when
neither can be located. Count a case skipped in multiple phases once,
with no location. A tracked frame may be a caller. The observation
does not establish why a prerequisite was unavailable.

## Validation and privacy

Send numeric file slots, one-based lines, fixed phase and origin
labels and counts. Keep reasons, identities, parameter values and
tracebacks inside the guest. Compare a private digest of **all**
identity-to-group assignments on both attempts per snapshot, including
the omitted tail. Omit this digest from the receipt. Report up to
64 groups per snapshot by descending case count with a deterministic
tie break. Reject missing or unexpected diagnostics, invalid ordering,
duplicate groups, invalid coordinates and impossible totals. Resolve
slots against the approved Git tree with slot zero reserved for the
added test. Bound each line by its tracked blob.

Return independent `before` and `after` groups with omitted case and
group counts. Equal groups cannot establish that the same cases
skipped. Compare the original suite outcomes separately. No skip can
earn a pass. These are guest observations under one pinned environment.
Project code can affect them. Protect the receipt because it contains
private paths.

## Verification and rollback

Run the 0166 suites. Exercise marker skips, shared fixtures, expected
failures, a dirty checkout, malformed locations and bounded rankings.
Check identical full-suite gates and no private text in output. Omit
the flag to return to the original receipt before reverting the CLI
and guest together.

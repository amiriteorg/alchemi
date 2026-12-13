# 0014 · Verify generated regression tests on the same mutation sample

## Context

A [test challenge](0008-test-challenges.md) can establish that a specific
implementation change violates a requirement while every project test still
passes. A generated test file may be ignored by the project, affect discovery
of existing tests or fail for an unrelated reason. Running the new suite once
on the original code cannot rule these out.

## Decision

Add `strengthen` to the Rust CLI. Share sample selection, snapshot checks and
trial execution with `challenge`. Keep generation and execution in the CLI and
evaluate evidence in `alchemi-core`. No new dependencies.

1. Require two passing baseline audits and a complete mutation sample.
   Select ordinary function cases and whole HTTP scenarios that expose a
   repeated mismatch missed by the tests. Prefer the example that covers
   the most remaining gaps, breaking ties in contract order. Stop without
   a patch if four selections cannot cover all confirmed gaps.
2. Run an observation inside the configured sandbox, passing inputs only.
   Check its JSON against the contract on the host. Include a digest of
   the observed, sorted JSON in a native test. Keep HTTP requests in order
   on one loopback server and check status, body kind and value together.
3. Add the tests in memory. Repeat the two passing audits and challenge
   exactly the same implementation sites. Require unchanged example failure
   and mismatch IDs, no lost detections and detection of each confirmed gap.
4. Reverse each generated assertion separately. The clean implementation
   must now fail the test command twice. On each previously missed mutation
   reverse all corresponding assertions and require two passes. Reconstruct
   each mutation locally and compare the snapshot before replaying it.
5. For Python, also check stable suite IDs, counts, no skips and exactly one
   failure per negative control. Remove just the generated IDs from a fresh
   collection and require its remaining fingerprint to equal the original.
   npm exposes command status only. The controls demonstrate discovery of
   the generated assertions but cannot establish full npm test identity.

Only the CLI's explicit `--format patch` may return the add-only diff,
limited to 64 KiB. `diffId` is SHA-256 over the patch byte length as a
big-endian unsigned 64-bit integer followed by the UTF-8 bytes. The separately
enabled MCP tool accepts only the latest passing audit snapshot. It uses
the operator's inputs, limits the sample to three sites and checks report
consistency before returning evidence.

## Consequences

The repeated runs cost more than a challenge. The greedy selection can miss
a smaller combination. An untested behavior can still change undetected.
A digest may freeze incidental behavior and can reveal a guessable value.
Review the requirement and the generated source, including inputs, before
sharing a patch. Untrusted project code could deliberately detect the harness.
The result describes observed behavior under this runner and sample.

Run `make check-strengthen` and `make check-python` for the live controls
and agent checks. To roll back, remove `--enable-strengthening`, stop invoking
`strengthen` and revert any separately applied test additions. There is no
persistent project state to migrate.

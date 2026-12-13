# 0020. Verify native Node test collection

Accepted

## Context

An npm test script can exit successfully with an empty file, skipped tests or
TODOs. A code change can also alter the set of tests that a project registers
without changing the total. Either outcome can hide a regression. The
[discount fixture](../../fixtures/node-tests/skipped) reproduces the first problem.

## Decision

A reviewed Node contract can require `nodeTests.minTests` from 1 to 10,000.
The policy participates in the snapshot ID. A separate `node:test` check
uses the pinned image's native discovery on the same runtime files. A manifest
is optional. Declared npm checks continue to run independently.

The fixed harness runs once per check in the [offline sandbox](0004-npm-sandbox.md).
It receives files and, for retention checks, the generated test identities.
It receives no independent acceptance answers. A file entry point prevents
workers from inheriting the bootstrap command. Each test file runs in a child
process. The parent matches start and completion events, checks per-file
completion and reconciles totals with the final summary. File fallbacks and
`describe` groups supply no test credit. An unavailable runner, incomplete
stream, cancelled tests or ambiguous identities prevent verification. A reported
failure takes precedence over skips and the minimum count.

The collector hashes a sorted list of entry paths and hierarchical test names
with SHA-256. It rejects duplicate identities, nesting deeper than 64 levels,
encoded identities over 4,096 UTF-16 code units and more than 10,000 tests.
Only counts and digests leave the collector. The CLI adds the policy and
status. MCP checks the evidence against the latest eligible audit.

- Repairs require the same suite on the failed baseline and both passing runs.
- Mutation runs with changed identities or disagreement between test stages
  are inconclusive. Build and typecheck remain prerequisites.
- Generated regression tests must appear under the expected file and name.
  Removing those identities from the expanded set must reproduce the original
  digest. The inverted assertions and replay controls still have to work twice.

## Limits and rollback

Trust the operator-selected local engine, runtime and image. Project code and
its output remain untrusted. Printed TAP is ignored. The event stream is
evidence from that runtime, with no tamper-proof attestation. Names cannot
establish assertion quality or reveal a changed implementation under the same
identity. A minimum cannot identify an omitted file if enough other tests run.
Native discovery may differ from custom npm scripts. Running both adds time
and can reject projects that need external dependencies or unsupported runner
events. The harness has a six-second deadline inside the existing stage limit.

Run `make check-node-tests` with the configured Node image and MCP dependencies.
Omitting `nodeTests` restores the previous npm-only test policy.

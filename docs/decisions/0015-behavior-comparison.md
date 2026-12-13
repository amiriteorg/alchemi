# 0015 · Compare a rewrite with a separate reference project

## Context

A rewrite can pass both the project tests and an independent acceptance
audit while changing the result between the supplied examples. The
[pricing rewrite](../../fixtures/rewrite-price) illustrates this at the
discount threshold. A [challenge](0008-test-challenges.md) measures whether
tests catch hypothetical edits. Here we have two actual implementations
and want to examine their observable differences.

## Decision

Add an opt-in `compare` CLI command. Use the existing v1 function contract
and offline runner. Keep comparison evidence in `alchemi-core` and sampling,
execution, rendering and export in the CLI. Keep MCP access optional.
There are no new dependencies or changes to existing command defaults.
[ADR 0030](0030-http-comparison.md) adds opt-in HTTP comparison to this
function comparison and covers the combined verdict.

- Require two separate local directories, an operator-selected image and
  socket and one shared specification. By default the reference supplies
  `alchemi.audit.json`. Explicit examples and checklist files supplement that
  specification. Use the normal audit snapshot algorithm on each project.
  Optionally check each ID before execution. Recheck both snapshots and
  inputs before output. This detects drift visible at those checks.
- Compare all function seeds in order, even duplicate calls. Generate up to
  16 extra calls, default eight. Visit up to 16 argument positions and nested
  nodes per seed in depth-first order to depth four. Try adjacent integers
  and zero, boolean inversion, removing or duplicating the final Unicode
  scalar or array entry, emptying strings or arrays and reversing arrays.
  Apply one edit per input, cycle through seeds, and deduplicate by module,
  export and serialized arguments. Skip generated arguments over 16 KiB.
  Require numeric magnitudes below 2^53 and representable input values.
- Each available call runs twice per project, one fresh container per run.
  Send a single project's runtime files and arguments. Only the host sees
  both replies and the expected value. Compare by the audit's JSON equality
  rules. Require stable replies on each side and agreement between the
  reference and every supplied seed. Contradictions, missing modules, failed
  calls and inconsistent runs leave evidence incomplete. Runner errors and
  invalid responses stop the command.
- Reports describe top-level differences, including numeric direction,
  array length changes and different object keys. Keep raw values, nested
  keys, requirement titles, logs and project contents out of the evidence.
  The operator can inspect new differences with `--format spec`, which
  copies the merged contract and appends one `REPLAY-NNN` requirement per
  changed generated input using its one-based trial number. Preserve every
  existing requirement and budget. Reject collisions, incomplete evidence
  and expansions beyond the existing contract limits. A supplied example
  that changed already has a check.
- The MCP operator selects the reference with `--compare-against` at startup.
  A client supplies only the latest passing candidate audit ID. Bind the
  result to that ID, the configured image and every audited case. Validate
  trial status, summary and exit code. Sample at most four additional calls.
  No contract export is exposed to the client.

## Consequences

The reference is a compatibility target. Review whether its behavior is
desirable, especially for inputs outside the intended domain. A matching
sample cannot establish equivalence, and code can recognize a test harness.
Keep the reference copy stable and trusted for the duration of a review.
Private contract exports include input values and reference answers.
Subsequent ordinary audits may display numeric mismatches. Reuse an export
as a self-contained specification without adding the same documents again.

Run `make check-compare` to test isolated execution, contract replay, repair
and the real MCP client. Roll back by removing the server switch and ceasing
to invoke `compare`. Neither checkout is modified. No migration is required.

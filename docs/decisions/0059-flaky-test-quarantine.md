# ADR 0059 — Track one repeatedly flaky native test

## Context

A [CI diagnosis](0058-ci-triage.md) can establish a flip on one check.
A single flip is weak evidence for allowing another change through a gate.
Test names and logs can also contain private input. Operators need a way
to track a specific recurring failure, keep it running and revoke the exception.

## Decision

Add operator-only `alchemi quarantine add`, `list` and `release`. Keep the
store outside the reviewed repository. Use a separate trusted directory
per project, controlled by the CI operator. Only the operator writes it.
Do not place it inside an artifact bundle, mount it into guests or let a
pull request supply its contents. No network service or credentials are
needed. The tracking note carries the local label `alchemi-quarantined`.
No GitHub labels, comments or issues are created.

### Admission

Use the trusted external contract and one committed snapshot. Run six
independent collections with the [existing isolated runner](0048-sandbox-runners.md).
Require at least three failures of the same single test and at least one
pass. All six collections must have the same nonempty suite and count,
satisfy the test minimum and skip nothing. Reject a second failure identity,
a multiple-failure run, unstable collection or incomplete evidence. Never
change test discovery or the candidate sources.

Store the six [trial records](0056-original-tests.md), commit, snapshot ID,
framework, label and scope ID. The scope covers the runner identity,
expanded contract, recognized test sources and selected root package
and TypeScript configuration. SHA-256 of the exact JSON bytes names the
note. The same test cannot have two active notes in one scope and suite.
An explicit release creates a separate marker and keeps the evidence.
The store accepts up to 512 notes, each at most 16 KiB. Use a single writer
and preserve released notes and markers together when backing up the store.
Writes publish a new file without overwriting existing evidence. The digest
detects changes to the bytes. It does not authenticate the writer.

### Opt-in gate

Only `alchemi ci --base ... --quarantine DIR` uses this policy. No changes
to default CI, nightly inventory, GitHub Action, MCP, audit, repair or
challenge decisions. The original CI comparison runs in full. Capture the
failed-set digest for this invocation only. A single failure is eligible
when all these conditions hold.

- The only current failure is the configured native check. All other
  current checks and outcomes passed. No missing checks, parse gaps,
  skips, changed suite, replay, current blockers or static findings.
- The active note matches the framework, suite, count and failing test.
  Both sides match its scope. The admission commit is reachable from the
  base, and the original snapshot and scope can be reconstructed.
- Two additional full head collections in fresh guests produce at least
  one pass and at most another failure of the same test. Both must supply
  complete consistent evidence. The store is unchanged when checked again.

Only then may the opt-in gate return 0 for a raw exit of 1. Keep the raw
verdict and behavior in `review.json` and `review.sarif`. Put the original
trial, matching note ID, retries, exclusion and both exit codes in a
separate `quarantine.json`. Show the decision in the Markdown summary.
No retry can clear an incomplete result. A missing or malformed store is
an input error. Nightly runs remain strict.

### Limits and rollback

Support Node's built-in runner, unittest and pytest. Test input paths
are inferred with the same conventions as original-test replay. Changed
helpers outside those paths can still change test behavior. A passing
retry cannot prove that a new intermittent bug is harmless. Investigate
the failure and release the note when ready. Production code may evolve
during quarantine. Changes to suite identity, recognized test inputs,
contract or runner require new evidence. To restore ordinary behavior,
release the note or omit the option. No existing data needs migration.

# ADR 0056 — Replay the original tests against proposed code

## Context

A generated change can edit an assertion to match a new bug. Even the
[collection digest](0020-node-test-collection.md) can stay identical.
The [price fixture](../../fixtures/test-replay) keeps the same test name
and changes the expected total at exactly ten items. Both versions pass
their own tests and the independent contract only samples nine and eleven.

## Decision

Extend [Git review](0038-local-git-review.md) and committed CI comparisons.
When the operator selects `nodeTests` or `pythonTests`, both native suites
pass and a selected test input changed, make three more isolated collections.

1. Repeat the base suite on the base sources. Require a nonempty collection,
   no failures or skips and the original suite digest.
2. Keep the candidate's non-test files. Replace the test inputs in memory
   with the base versions, including deleted files and excluding additions.
   Collect and run the original suite in a fresh guest.
3. Repeat step 2 in another fresh guest. Require the same collection count,
   original suite identity, no skips and identical failure counts and digests.

Never write the mixed tree into Git or the checkout. Use the same operator
image, engine, guest limits, suite selection and input validation. Check the
contract and snapshots again before reporting. Never send the independent
answers, previous outcomes or failure digests to the candidate.

Use the existing test path conventions, including test directories, Python
test modules and `conftest.py`. Also recognize Node stems starting with
`test-` or ending in `-test` or `_test`. Only consider files selected for
the active runtime. If a changed test input is itself an acceptance call
or HTTP entry point, decline to restore it and leave replay unverified.
The combined snapshot must fit the normal 1,000-file and 8 MiB limits.

## Evidence and limits

Add optional `comparison.testReplay` to version 1 review JSON. Its `files`
are the changed test paths. The `control`, `first` and `second` trials
contain counts and suite identity. A failure includes a SHA-256 digest of
the sorted failing IDs using the suite's framework and encoding. Missing
trials are null. Never export test names, assertion text, logs or values.

- Two agreeing failures add `original tests` to regressions. With complete
  evidence this blocks review with exit 1. The individual audit verdicts
  remain unchanged.
- Two passes preserve the usual comparison decision. Changed suite
  identities still need review.
- Missing evidence, collection changes, skipped tests or disagreements
  make replay unverified. Review is incomplete and exits 2.
- Static reviews, nightly inventories of a single commit, npm-only checks
  and unchanged test inputs do not request replay. A failing native suite
  still receives the normal comparison decision.

A replay failure establishes a repeatable incompatibility. Intentional
contract changes can also cause it. Review the changed requirements before
adjusting the tests. Path conventions can miss helpers or treat production
files as tests. A repeatable failure can include runtime errors inside a
test. Two attempts cannot rule out flakiness or provide tamper-proof
attestation. Keep independent acceptance examples.

## Compatibility and verification

Upgrade the CLI, MCP server and any separately provisioned guest harness
together. MCP validates the expected paths, counts, digests, repeated
outcomes, regressions, verdict and exit status. Older strict readers may
reject the additional field. Roll back the tools together. There is no
persisted state to migrate and no new dependency.

Run `make check-review` with the Node, browser, Python and pytest images
and locked MCP dependencies, then the native collection, sandbox, MCP,
CI and GitHub review tests. Include the same-name price change, a harmless
edit, failed discovery, nightly exclusion and a mobile offline report.
The GitHub adapter tests use a local fake service or run offline.

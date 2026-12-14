# ADR 0068 — Web test inputs and declaration files

## Context

Browser suites often discover checks dynamically. In one project, an
end-to-end harness selects files ending in `-checks.mjs` from its own
directory. The previous graph reported each check as production code
missing a test import. It also missed some file names already recognized
by [native replay](0056-original-tests.md). In the other direction, a
declaration under `tests/` could make a production module appear reachable
even though the declaration has no JavaScript output.

## Decision

Use the same static classification for audit, Git review and index impact.
Keep existing test conventions. Additionally, for supported JS, JSX, TS,
TSX, MJS, CJS, MTS and CTS files, recognize an exact `e2e` directory,
a `test-` filename prefix and stems ending in `-test`, `_test`, `.cy`
or `.e2e`. Matching is case-sensitive. An end-to-end folder can include
fixtures and helpers. A candidate is a reason to inspect a suite. It
does not establish discovery, assertion coverage or a passing test.

Keep the existing JSON shape. Candidate modules count towards
`summary.testFiles`, seed the static import traversal, appear under
`impact.tests` and receive a removal advisory on deletion. Unchanged
imports remain in the index. Recompute impact on warm reads.

Treat `.d.ts`, `.d.mts` and `.d.cts` as declarations even under test
directories. Parse and link them for dependency impact, retain syntax
failures, and keep `reachedByTest` null. Neither a declaration nor an
import chain through it establishes test reach. Ordinary TypeScript
type-only imports outside declaration files remain an approximation.

Preserve existing native collection, original-suite replay, source
budgets and removed-export checks. No new path grants execution or
exempts code from a budget. Keep these paths outside the repair, mutation
and sandbox preview target sets, including case variants. For legitimate
production files with a matching name, review the edit manually and run
the independent contract against the change.

## Verification

Run the graph unit tests and the CLI audit, index, review and inspect
tests. Check both snapshots of a removed test, declaration syntax,
budget enforcement, rejected repair targets and reuse of the index.
Repeat the shared suites in [ADR 0055](0055-build-links.md), plus the
sandbox, Node tests, Python, suggestions, fixes and strengthening suites.
Compare two static inventories of the same pinned web project, preserving
all findings unrelated to test reach and keeping behavior unverified.

Roll back by reverting the classification and target checks together.
There is no cache migration or change to repository configuration.

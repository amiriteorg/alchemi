# 0027. Reconcile exported Snyk advisories with npm lockfiles

Accepted

## Context

An export can identify the same package through multiple direct dependencies.
A clean export can cover only one project in a large checkout. Reviewers need
to see which inputs match and which dependencies deserve attention even when
all examples pass.

## Decision

Accept an offline subset of [Snyk CLI test results](https://github.com/snyk/cli/blob/main/src/lib/snyk-test/legacy.ts).
The CLI owns the file inventory and reads each input as a regular UTF-8 file
up to 2 MiB. The adapter parses JSON and validates paths in memory. Alchemi
never starts Snyk or installs packages to import a report.

- Accept one object or an array of 1–16 distinct npm targets. Require
  `packageManager`, `targetFile`, `dependencyCount`, `ok` and `vulnerabilities`.
  Require zero findings for `ok: true`, a positive dependency count for any
  finding and a matching distinct ID count when `uniqueCount` is supplied.
  Reject explicit errors, a declared severity threshold above low and license
  issues. OSV imports also reject errors on reports, source results and packages.
- Resolve a manifest or lockfile target to its local pair, including when
  there are no findings. Compare root name, version and dependency maps to
  [npm lockfile v2 or v3](https://docs.npmjs.com/cli/v11/configuring-npm/package-lock-json/).
  Require a versioned installed entry for every required direct production
  dependency and a reported count large enough to include them.
- Use `id`, `packageName`, `version`, `severity`, `from` and optional `fixedIn`.
  Accept up to 10,000 rows, 2–32 steps including the project and up to 16
  distinct fix versions per advisory. Require a declared edge and the nearest
  matching installed copy at each step. Handle scoped names, nested copies
  and hoisting. Check exact version requirements. Reject links and mismatched
  aliases along a reported path. Alchemi does not resolve ranges, apply
  overrides or reproduce npm installation.
- Group by lockfile, advisory ID, package and version. Require consistent
  metadata. Count distinct paths per group and retain their distinct first
  dependencies in `dependency.via`. The lockfile location at line one denotes
  the whole file. Keep these issues out of line overlap and patch selection.
  Suppress raw export messages and descriptions. Package names, relative
  paths, versions and advisory IDs may still be sensitive.
- Audit JSON records the scope, lockfile count, per-project totals and up to
  16 uncovered lockfile paths. Scope `all` requires every inventoried
  `package-lock.json`. Scope `listed` permits gaps. Both recheck the report,
  scope, inventory paths and covered file hashes before returning output.
  `--snyk-id` pins this identity independently of executable snapshots and
  review imports. Uncovered file contents are outside that identity.
- MCP accepts startup options only, checks output consistency and keeps
  imported dependencies separate from tools that evaluate other snapshots.

## Consequences

The [synthetic example](../../fixtures/dependency-demo) has three paths and
two findings. A passing example and a high-severity blocker can coexist.
Critical and high findings block an audit. Medium and low findings prompt
review. No dependency result establishes a behavior or a verified upgrade.

An input pin detects changes after first import. It cannot authenticate the
producer, establish age, detect hidden filters or guarantee complete upstream
coverage. The reported dependency count comes from the export. A clean
report has no advisory paths to trace. Yarn, pnpm, v1 lockfiles and workspace
links are outside this first implementation.

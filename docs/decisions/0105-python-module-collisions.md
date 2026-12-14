# ADR 0105 — Resolve Python targets that share a runtime module name

## Problem

The interpreter can preload a module before the disposable guest adds the
project root to its search path. For example, importing a staged
`site/models/planetary.py` as `site.models.planetary` can stop at Python's
own `site`. Moving the source to another directory would change the snapshot
being tested. Removing interpreter modules would affect the test harness.

## Decision

Embed one trusted loader in the fixed Python call, unittest and WSGI
programs. The WSGI service loads the application in the child process.
The macOS guest reads the loader alongside the other trusted scripts and
translates the staging root in each. Keep isolated startup, the existing
guest inputs and the host's decision about evidence.

Require the requested file to resolve inside the staging root. Look up
the top-level name before importing the target. When Python reports an
origin outside that root, import through a private package rooted at the
staged tree. Its stable name keeps unittest identities repeatable and its
shared package cache preserves initializers and relative imports across
test files. Other targets keep their ordinary dotted names.

Check the loaded module's resolved file against the requested file even
when a same-named package would return the right answer. Never retry a
failed import. Absolute imports follow Python's existing search rules.
This does not rewrite project code or alter pytest collection. The check
detects accidental misresolution. Project code still runs inside the
guest and can influence its own Python interpreter.

## Verification and rollback

Run the [sandbox checks](0048-sandbox-runners.md), Python and API suites.
With the pinned Python image and local socket configured, run

```sh
cargo test --locked -p alchemi-cli --test python --test api --test run_tests module_collision -- --include-ignored
```

Exercise a namespace package, a regular package, a single file, a WSGI
handler, full and selected unittest collection, changed answers, a broken
initializer and a competing package. Verify each selected test twice.
Rebuild the macOS image with the matching helper and scripts before live
VM verification. To roll back, restore the previous CLI and matching
guest image together. No report or configuration migration is needed.

# ADR 0107 — Pin packaged hook text and version metadata

## Context

Installer tests often copy files from a packaged directory and compare
versions. A missing hook can fail many tests before the installer reaches
the behavior under review. Opening every extensionless file or activating
hooks in a checkout would grant scope the tests do not need.

## Decision

Extend the external v1 [input manifest](0095-test-input-manifests.md)
for committed Python selections. Accept a visible regular 100644 file
with the exact basename `VERSION` as data in `fixtures` and in manifest
fixture comparisons. Keep the standalone `--fixture` list unchanged.

Accept `hooks/pre-commit` and `hooks/pre-push` beneath any allowed
directory, including the repository root, in `shellSources`. Require an
exact first line of `#!/bin/sh`, `#!/bin/bash` or `#!/usr/bin/env bash`
terminated by LF on both host and guest. Existing .sh files retain their
header rules. Keep the [shell source limits](0098-selected-helper-sources.md),
exact committed SHA-256 checks and modes 100644 or 100755. Keep hidden
paths, links and arbitrary extensionless programs out. Record each pin
under its approved role and bind it to the selection.

The guest writes ordinary files without executable bits. Alchemi never
installs these hooks or changes Git configuration. Treat them as code
during review since tests can use an interpreter. Preserve guest mounts,
deadlines, [image tool eligibility](0106-image-tools.md) and isolation.
A permission failure can still occur if a test expects direct execution.

Missing-input suggestions use the path and Git mode. A shell source hint
does not validate the header or approve staging. MCP accepts historical
mode-based hints, validates new pin roles and preserves approvals on
replay. Older agents may reject the new names. Upgrade CLI and agents
together. To roll back, remove these pins and regenerate the selection
with the older tools. A changed selection needs a new external approval.

## Verification

Run the 0106 suites and the following checks with the Python image and
local socket configured as for `make check-python`.

```sh
cargo test --locked -p alchemi-cli --test test_inputs packaged_inputs -- --include-ignored
cargo test --locked -p alchemi-cli --bin alchemi run_tests
npm --prefix packages/alchemi-mcp run build
node --test packages/alchemi-mcp/test/selected.test.mjs
```

Check missing-file hints, a VERSION probe, both Git modes, a dirty
checkout, stale pins, hidden paths, unsupported headers and agent replay.
A passing selected test remains separate from repair verification.

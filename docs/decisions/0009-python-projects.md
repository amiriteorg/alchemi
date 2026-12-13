# 0009. Verify Python project tests and implementation logic

## Context

The Python example runner can exercise a specified function even if a project's
own tests are missing or ineffective. The [library fixture](../../fixtures/python-library)
has passing project tests for days two and eight. The acceptance example covers
day seven, when the loan is still free.

## Contract

Add an optional `pythonTests` field to the v1 audit contract. The two values are
`unittest` and `pytest`. Reject other values and reject selection on Node contracts.
Existing contracts omit the field and keep their original execution scope.
Python audits now check syntax and configured function budgets. Invalid or unsupported
Python syntax can therefore turn a previously passing audit into a failure.
When test files are visible and no framework is selected, report a review item.

The existing test check can carry optional `suite` evidence with framework, digest,
collected, passed, failed and skipped counts. Only aggregate counts and a digest
cross the runtime boundary. A failed test fails the check. Empty, skipped or
incomplete runs cannot pass. Challenges and repairs include `suiteId` when observed.
Python challenges require a selected suite. A changed set of collected tests
prevents an accepted repair and makes mutation results inconclusive.
A passing Python audit with a suite enables the opt-in MCP challenge tool.
Use a matched CLI and MCP package for new fields. To restore example-only
execution, remove the optional field. Older binaries reject the new field.
Rolling back both binaries restores the previous static analysis. No stored
data requires migration.

## Execution and trust

Reuse the [audit sandbox](0005-repository-audit.md) and its explicit image and socket.
A fixed Python entry point runs with isolated imports and bytecode writes disabled.
It writes only the selected Python sources into the disposable work directory.
No host checkout mounts, package installation, network access or caller-supplied
commands are involved. The project suite and each independent example run in
separate containers. Test execution gets no acceptance cases, expected values,
host environment secrets or other project files. Use only a trusted runtime image.

- For unittest, load `test*.py` and `*_test.py` modules using their dotted paths
  relative to the project root. Verify each import resolves to the intended file.
  Run the collected tests and check their identities against observed outcomes.
  Subtest failures count against the parent. Arbitrary package-level discovery
  hooks and custom runners are outside this model.
- For pytest, use its default Python test patterns. Disable third-party plugin
  autoload and the pytest cache. The image must already contain pytest.
  No repository configuration, fixtures on disk outside the Python snapshot,
  environment-specific paths or external services are provided. Python
  `conftest.py` hooks can still execute in the container. A skipped collection
  or deselection leaves the check unverified.
- Treat missing, inconsistent, truncated or malformed results as unverified.
  The Python harness limits itself to six seconds and the host enforces the
  existing ten-second stage limit. The digest covers the framework and sorted
  collected test IDs. It detects changed test selection, including conditional
  discovery. It does not prove a test made useful assertions. Project code
  shares an interpreter with its test framework and could fabricate outcomes.
  Review the test sources and keep the acceptance contract independent.

## Local review and dependencies

The MIT-licensed `tree-sitter-python` 0.25.0 grammar is the only new Rust
dependency. The published crate includes the MIT license. It lets the adapter
parse source and locate operators without importing candidate code on the host.
Only the CLI resolves dotted imports against the known snapshot. Package
initializers, aliases, dynamically loaded modules and nonstandard layouts can
make the graph incomplete. Reachability is a hint, never a coverage guarantee.
The parser also identifies simple empty exception handlers, placeholder raises
and function line budget violations. The Python repair generator tries numeric
boundary comparisons tied to a failed example. The mutation engine samples
comparisons, equality, arithmetic and boolean operations.

The optional [pytest image](../../tools/pytest.Dockerfile) pins pytest and
its runtime dependencies for offline execution. The installed distributions
declare MIT for pytest, iniconfig and pluggy, Apache-2.0 OR BSD-2-Clause
for packaging and BSD-2-Clause for Pygments. The base image and its components
retain their own licenses. The normal unittest runner uses the Python standard
library only.

# ADR 0091 — Python package roots in contract review

## Context

Adding a contract to a Git review used to drop every `pyproject.toml`
from import resolution. A test could therefore disappear from the impact
report as soon as the operator enabled execution. The same issue affected
nightly inventories.

## Decision

Read Python manifests under the ordinary Git and working-tree review
limits. Resolve each side separately with the [existing Hatch rules](0087-python-roots.md).
An invalid nested declaration still ends inheritance. Contract review
uses only those roots and any independently pinned npm workspace.
No new TypeScript, Cargo or Swift inputs enter this review mode.

Compute findings and impact before extracting the ordinary audit inputs.
Only those inputs reach execution, snapshot hashing, replay and quarantine
observation. A manifest alone cannot satisfy the source requirement.
Restore the host metadata for the final working-tree comparison so a
concurrent edit invalidates the report. Committed reviews use the selected
Git objects on both sides.

## Compatibility and checks

The CLI and MCP schemas and exit code meanings stay unchanged. Static
findings and changed paths can differ. A contract report can show a lost
import and equal execution IDs after a manifest-only change. The static
link says nothing about whether the test ran.

Run the [Python root suites](0087-python-roots.md), the CLI
`snapshot_tests`, `make check-ci check-github-review check-github-org-runtime`
and the full profile. The live review fixture removes a nested declaration
and checks the resulting missing import, unchanged IDs and passing case.
Rolling back restores the previous link selection without a data migration.

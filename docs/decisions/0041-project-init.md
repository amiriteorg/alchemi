# 0041. Initialize local configuration and opt into scan schema 2

Accepted for CLI development.

## Context

A monorepo can contain several stacks. Existing tools consume a JSON array
and the stdio agent validates its own response shape. Inferring one platform
for a whole project or silently changing the array would break these uses.

## Decision

`init [path]` is the explicit request to create one configuration. It checks
marker names with the same ignore rules as scan, prunes additional build and
dependency trees, and visits at most 100,000 entries. The walker skips symlinks.
The operator chooses the root and must keep it stable during the operation.
Concurrent replacement of directory components is outside this guarantee.

The CLI serializes a sorted set of stack hints, validates the result with
the scan loader, then persists a temporary file in the same directory with
no replacement. Preview prints those same bytes without creating a file.
Tool discovery checks for matching filenames in absolute PATH entries only.
It sends names to stderr and never invokes the files. There is no simulator
enumeration, tool installation, model selection or command discovery in this
step. Reviews, repairs and MCP requests never initialize a project.

A missing version keeps the existing top-level `disabled_rules` layout.
Version 2 accepts optional project, privacy and sandbox tables. Only the
project table may contain `disabled_rules` and `stacks`. Unknown keys, unknown
stack names and duplicate stacks fail. The CLI continues validating IDs
against built-in rules. If present, privacy must specify false for telemetry
and sandbox must specify off for network. Hints have no effect on scan scope,
snapshots or authorization. Only disabled rules affect the built-in policy.

The CLI alone selects scan output version. The default v1 array and agent
messages retain their existing fields. The v2 JSON envelope identifies the
version even for empty scans. It projects each finding with a platform hint
from its own normalized path. Web sources and npm manifests map to web,
Swift and recognized Apple files to apple, Python, Go, Ruby and PHP source
to server, and ambiguous inputs such as Rust to other. These are conventions
and may differ from the actual deployment environment. Privacy and concurrency
are available categories for future producers. No new analyzer runs.

SARIF 2.1.0 uses run and result property bags for v2 metadata. The
`alchemi/v1` fingerprint algorithm and source hash policy remain unchanged.
Importers continue to validate the actual local artifacts independently.

## Compatibility and rollback

Select version 1 or omit the flag to restore the previous output. Before
downgrading the CLI, move the disabled rule list back to the top level and
remove the version and tables. An older reader rejects a new config.
The [CLI tests](../../crates/alchemi-cli/tests/init.rs) cover creation,
strict parsing and preserved files. Scan and import tests compare formats
and reject stale v2 SARIF artifacts.

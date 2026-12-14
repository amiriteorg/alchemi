# ADR 0087 — Python test imports outside the project root

## Context

A test can import a package installed from a directory under `src`.
A test can also add a sibling directory to the interpreter search path
before importing a helper. Looking only in the repository root misses
both relationships and can produce an incorrect `testing.no-import`
finding. See the [examples](../../fixtures/python-roots).

## Resolution

Static Git review, inspection, tracing and indexing read each
`pyproject.toml` as data. Look up the nearest enclosing project within
64 directory levels. An unsupported or malformed nested project stops
inheritance. Require the `hatchling.build` backend and a literal
`tool.hatch.build.targets.wheel.packages` list. Map each directory's
last component to its package name within this project. Allow up to
256 entries of up to 1,024 bytes each. Skip alternate backends, custom
backend paths, hooks, file selection overrides and source remapping.
Never install a build backend or infer a package from a directory name
alone. Keep this metadata out of execution snapshots.

The syntax adapter recognizes one top-level
`sys.path.insert(0, str(directory))` after explicit imports of `sys` and
`Path` from `pathlib`. Use the bounded paths from
[ADR 0081](0081-python-file-imports.md). Apply the directory only to
the immediately following sequence of absolute imports. A supported
insertion also allows the existing file loader recipe to continue.
The extractor records `root:<relative directory>:<dotted name>` on
the import line in the private index. Count repeated paths toward the
Python import byte budget. These sites do not supply bare function
bindings. No source text is added to trace output.

Resolve against selected files in the same snapshot. Skip competing
targets, duplicate declarations, paths outside the snapshot and
ambiguous top-level ownership. Changes to package metadata trigger
relinking even for unchanged source files. Dynamic paths, aliases,
arbitrary control flow, installed packages and interpreter state
remain outside this static analysis. A candidate test still requires
independent collection and execution.

## Compatibility and checks

CLI and MCP schemas and exit codes are unchanged. Static snapshot IDs
now include selected Python manifests. Tag Python cache digests with
`py-load-v2:` to force a fresh parse of earlier syntax facts without
changing the source hash algorithm. Rolling back also triggers a refresh.
Run the [trace suites](0086-test-paths.md) and `make check-python`.
Check Git removal, legacy cache refresh, manifest edits, shadowing,
ordered imports, escapes, nested projects and the execution input boundary.

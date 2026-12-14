# ADR 0086 — Explain a test dependency

## Context

A list of affected tests gives an agent a starting point. For an indirect
link, the agent also needs to find the test, inspect intermediate imports
and decide which command exercises the path. In a workspace, some tests
may belong to a separate integration suite.

## Decision

Add `alchemi trace-tests . --focus FILE` and the read-only MCP tool
`alchemi_trace_tests`. An optional `test` selects one existing test
candidate. The CLI alone can select a local commit with `--head REV`.
Read working inputs with the index snapshot reader or committed blobs
with the Git review reader including Swift and build metadata. Check the
snapshot or revision again before returning. Use the inspection snapshot
ID over ordered paths and source bytes. Never consult a persistent index,
run project code or accept a root or revision in an MCP tool call.

Use the current graph algorithms for Python imports and file loaders,
web imports, workspace exports, TypeScript outputs, Rust dependencies
and unique same-directory direct Swift calls. Retain relative paths
containing spaces for in-memory tracing. Exclude declaration files and
explicit TypeScript type-only imports from these paths. The ordinary
index still records type sites. Do not infer semantic binding, installed
packages, custom import roots, test collection or execution.

Walk incoming links breadth first. Record a single next hop toward the
focus on the first visit to each file. Stable file and syntax traversal
break ties. Each test appears once. Cycles, repeated references and
self-imports cannot multiply the search. Use the existing test path
heuristics including Swift filenames ending in `Tests.swift`. The focus
itself never counts as a test of itself.

## Interface and limits

The v1 report contains `focus`, `snapshotId`, optional `headCommit`,
`behavior` fixed to `unverified`, `total`, `truncated` and `tests`.
Each path gives the test and ordered steps with relative file, one-based
line, kind and target. Omit source text, identifiers and package strings.
Treat paths as untrusted project data. Return the first 50 candidates in
distance order and the full count for the selected scope. Use `--test`
to inspect a candidate beyond this limit.

Exit 0 for a complete query, including zero recognized paths. A missing
path can reflect a dynamic loader, custom Python search path or test naming
convention. Exit 2 with no result on malformed inputs, syntax errors, a
changed snapshot or an exceeded bound. Keep the existing source limits,
500,000 sites, 256 steps per returned path and JSON under 1 MiB. MCP
validates counts, selection, continuity, acyclicity and the fixed behavior
status. It serializes calls through the existing request gate.

## Verification and rollback

Use the graph, build-links and python-file-links fixtures and the suites
in AGENTS.md. Cover workspace exports in a dirty checkout, type-only
controls, cycles, shortest paths, truncation, invalid paths, Swift
ambiguity, Rust includes and real stdio requests. Remove the command
and MCP registration together to roll back. No index migration or
additional service is required.

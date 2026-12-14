# ADR 0127 — Trace imports in Python subprocess scripts

## Context

A test harness can run a second interpreter with a script supplied
as a string. The normal import graph correctly treats strings as
data. An agent investigating a missing test path still needs to
find the relevant test file before writing a redundant test.

## Decision

Add an optional second pass to [trace-tests](0086-test-paths.md).
Use the same stable input, commit check and size limit. Only inspect
candidate Python tests other than the focus, respecting the test
filter. Parse with the existing Python grammar. Never run or evaluate
any part of the project. The parser recognizes the following pattern.

1. The test module explicitly imports subprocess and Path from pathlib.
   A direct run, check_call, check_output or Popen call supplies a
   list with a Python launcher, the literal flag `-c`, a script and a
   directory. Recognize python, python3, sys.executable and conventional
   Python variable or attribute names. The launcher can use str().
2. A module-level helper can also forward its final positional parameter
   and trailing variadic arguments to this list, directly or through
   map(str, args). Check the visible forwarding statement and argument
   positions. Ignore duplicate helper definitions. Accept an explicit
   Path(__file__) ancestor with optional resolve and literal subdirectories
   as in [file loads](0081-python-file-imports.md).
3. Parse a triple-quoted literal with either a raw prefix or no escapes.
   Ignore interpolated strings, malformed bodies and unrelated literals.
   Require a module-level sys import and `sys.path.insert(0, sys.argv[1])`.
   Inspect only the immediately following run of absolute imports.
4. Require the module to resolve uniquely in the snapshot and to match
   the explicit directory itself. A root-only fallback is insufficient.
   Use the original import statement line, even for an aliased import.
   Multiple names linking the same statement to the focus count once.

This analysis cannot establish variable bindings, interpreter identity,
control flow, collection, assertion reachability or branch coverage.
Keep hints out of graph facts, caches, reviews, plans and all proof
decisions. Use the private inbox to suggest the opt-in tool.

## Contract and rollback

Use `--embedded-python` or MCP `embeddedPython: true` only with Python
paths. Return an additional v1 `embeddedPython` object with its own
`total`, `truncated` and up to 50 distinct sites in path and line order.
A site exposes only the relative test path and one-based call, launch
and import lines. Keep behavior unverified. The CLI rejects invalid
selections with exit 2. Bound expanded import data per file to 2 MiB,
50,000 hints per file and 500,000 per query. Retain the 1 MiB output
limit. MCP checks the opt-in, selection, counts, order and line fields.
Omit the flag for the original report. There is no migration.

Test both launch forms, duplicate and ambiguous candidates, inline
syntax errors, altered arguments, non-Python launchers, truncation,
selection, freshness, privacy and unchanged test plans. Run the 0086
and 0067 suites plus `make check-python`.

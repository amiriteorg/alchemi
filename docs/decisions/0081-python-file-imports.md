# ADR 0081 — Python file imports in test impact

## Decision

Follow a limited form of Python's [direct import recipe](https://docs.python.org/3/library/importlib.html#importing-a-source-file-directly)
in audit, Git review, inspection and the private index. Some tests
load a script from disk without a dotted import. The
[fixture](../../fixtures/python-file-links) reproduces the resulting
missed test and incorrect `testing.no-import` advisory.

Read only the existing Python syntax tree. Track ordinary top-level
assignments after `from pathlib import Path` and `import importlib.util`.
Require a simple literal module label, a path rooted at `Path(__file__)`
and the following chain in source order.

1. `spec = importlib.util.spec_from_file_location(label, path)`
2. `module = importlib.util.module_from_spec(spec)`
3. `spec.loader.exec_module(module)`

Match the spec by assignment site. Allow the corresponding
`sys.modules[spec.name] = module` registration. Skip unmatched calls,
comments, bare string mentions and partial recipes. Rebinding a tracked
name drops its prior value. Additional imports discard tracked values.
Stop at unsupported control flow, complex assignment or definitions.
This is a static estimate. Runtime changes to the interpreter, custom
import hooks, monkey patches and aliases are outside its scope.

## Resolution and bounds

Accept an optional literal `.resolve()` and [parent access](https://docs.python.org/3/library/pathlib.html#pathlib.PurePath.parents)
using `.parent` chains or a nonnegative literal `.parents[n]`. The
importing directory is level zero. Allow up to 32 levels above it.
Support directory variables and up to 32 plain quoted components per
division expression. Keep only ASCII letters, digits, dot, underscore
and hyphen. Reject empty, current and parent components. Limit path
expressions and resulting identifiers to 1,024 bytes each. Track up
to 256 simultaneous names. Charge every link against the existing
Python import byte budget. Unsupported paths can leave tests unlinked.

Store the relative module specifier with a `file:` prefix and the line
of the spec call. Never retain the module label as part of the link.
Resolve an exact selected Python file inside each snapshot independently.
No host filesystem access, package fallback or automatic execution.
A missing previously resolved target uses existing review diagnostics.
File loads do not supply bare function names to call resolution.
Test selection is a hint. Run the relevant tests independently.

## Compatibility and verification

Keep [index v1](0046-incremental-graph.md) and its source-only snapshot
ID. Tag stored Python digests with `py-load-v1:` under the row checksum.
Reading an intact untagged row forces one fresh parse. A previous binary
also reparses a tagged row when rolling back. Failed refreshes still
roll back the entire transaction. Existing non-Python cache rows are
unchanged. No cached facts enter verification of a repair.

Run the shared [build-link checks](0055-build-links.md) and
`make check-python`. Check a cold and warm cache, an untagged Python
row, creation and removal of the module, mismatched specs, path escapes,
shadowed bindings, and partial recipes. Compare the same two Git
commits before and after the change. Static behavior remains unverified.

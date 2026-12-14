# ADR 0095 — Explicit inputs for selected Python tests

## Context

Some Python suites read large models or hundreds of small icons. The
[original fixture flags](0093-selected-python-tests.md) allow 32 small
files. Adding all project sources and all assets can exhaust the guest
budget even when only a few test modules are relevant.

## Decision

With `run-tests --head REV --input-manifest`, read a single UTF-8 JSON
object of at most 256 KiB from standard input. The operator owns it.
Reject unknown or duplicate keys. Require the three fields in the
[example](../../README.md#pin-a-larger-set-of-inputs).

- `version` must be the integer 1.
- `pythonPaths` must list 1–512 distinct relative Python file or
  directory paths. Resolve literal paths against the full visible Python
  snapshot. Directory expansion uses component boundaries. Reject missing,
  empty, duplicate or overlapping selections. Require every requested test
  and check any import root against the selected Python sources.
- `fixtures` maps up to 512 literal file paths to lowercase SHA-256
  digests. Allow the original suffixes and `.svg`. Read regular,
  non-executable Git blobs up to 2 MiB each at the resolved revision.
  Reject links, hidden paths, known build manifests, invalid UTF-8,
  NULs and missing or mismatched pins.

[ADR 0096](0096-selected-test-diagnostics.md) adds YAML.
[ADR 0098](0098-selected-helper-sources.md) adds Markdown, TOML, `.conf` and
separately approved shell text.

The original snapshot ID is checked before selection. The complete
guest input still has to fit 1,000 files and 8 MiB including paths.
The host treats SVG as text and never renders it or resolves references.
As with other fixtures, the untrusted guest can read all staged data.
Keep secrets and independent acceptance answers out of the manifest.

## Evidence and compatibility

Only manifest runs emit the sorted `pythonPaths` field. Both the report
selection ID and guest selection digest include a manifest marker, the
sorted paths and the resolved list of Python file names. Preserve the
fixture hashes, import root, framework and optional asyncio binding.
The report selection ID also includes the full snapshot, runner,
collection minimum and requested test set. Older guests omit the new
binding, leaving the result unverified. Invalid input exits 2 without a
partial report. Existing `--fixture` behavior and limits are unchanged.
The two input modes cannot be combined.

A scoped run can omit plugins, helpers or setup modules. Passing it
cannot establish that all project tests pass. Compare both collections
and outcomes against an unscoped control where feasible. Repeat with
one group of fixtures removed to check which inputs affect the results.
Keep acceptance, full-suite, repair and challenge evidence separate.

Run the 0094 checks and the test_inputs suite. To roll back, remove
the optional CLI flag and guest support together. No stored data changes.

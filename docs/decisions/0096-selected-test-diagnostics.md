# ADR 0096 — Repeated failure categories for selected Python tests

## Context

A test can fail because an assertion disagrees with the implementation,
a helper cannot import a dependency or a subprocess cannot find a file.
The [selected runner](0093-selected-python-tests.md) keeps identifiers,
paths from exceptions and test output in the guest. Agents still need a
way to prioritize controlled rechecks without collecting raw logs.

## Contract

`run-tests --diagnose` requests an optional failure profile. Bind that
choice to the host selection ID and the per-file guest digest. Without
the flag, omit the request and report fields and preserve ordinary
selection IDs. Refresh prebuilt guests before using this option.

For each failing test, inspect the exception type in the guest. Use
unittest result callbacks and completed pytest reports. Count each
collected identity once, including a parent with multiple subtests.
Ignore exceptions from cases outside the final failing set.

| Category | Signal |
| --- | --- |
| `assertion` | AssertionError |
| `missingFile` | FileNotFoundError, including some missing executables |
| `import` | ImportError, including ModuleNotFoundError |
| `permission` | PermissionError |
| `timeout` | TimeoutError or subprocess.TimeoutExpired raised inside a test |
| `process` | subprocess.CalledProcessError |
| `multiple` | Different categories for one failed identity |
| `other` | Another exception or a failure without a captured exception |

The guest supplies category counts and a digest over sorted pairs of
failed test identity and category. The host checks a fixed vocabulary,
positive counts, a bounded sum equal to the failure count and digest
format. All original trial validation remains in effect. Missing or
malformed evidence invalidates that attempt. Guest code runs in the
same interpreter as the tests and may misreport its own outcomes.

With the flag the v1 report includes `diagnose: true` and per-file
`diagnostics` with `state`, `failures` and `next`. The host supplies all
guidance from fixed text. Only `repeated` observations can expose
counts. Changed trials or assignment digests produce `changed`, even
if category totals match. Missing results produce `incomplete`.
Both force an unverified verdict. A collection failure or guest deadline
may leave no observation. A category cannot establish a root cause.
Keep skipped tests and minimum collection checks in the original gate.

## Controlled inputs

Some tests inspect configuration as data. The [manifest](0095-test-input-manifests.md)
accepts exact pins for UTF-8 `.yaml` and `.yml` files subject to the same
size, file-mode and metadata restrictions. The host neither interprets
them nor launches services from them. Never supply secrets. To check a
fixture hypothesis, repeat with only that pin changed and compare both
collection digests before interpreting a change in outcome.

Run the 0095 verification suites, the CLI run_tests unit tests and the
live Python checks. Roll back by omitting the diagnostic flag and YAML
pins. No persisted state changes.

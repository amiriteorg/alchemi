# ADR 0093 — Repeat selected Python tests in isolation

## Context

A [test plan](0092-test-plan.md) can identify a useful file even when
an unrelated integration suite cannot load. Running one file at a time
also makes it possible to spot a missing fixture and compare the results
with and without that data.

## Selection

`run-tests` accepts the snapshot ID from `test-plan` or `trace-tests`
and 1–64 unique Python test paths. The snapshot ID binds the input tree.
The operator chooses the tests independently. Use the same working tree
or the same local `--head` for both commands. Reject stale inputs before
execution and compare the working files or resolved revision again before
returning a report. A selection ID binds the source snapshot, fixture
pins, runner identity, framework, optional import root, minimum collection
and sorted paths.

Send visible Python files only by default. The operator can add a single
relative import directory with `--python-root`. It must contain Python
source in this snapshot. Never infer execution policy from build metadata.
With `--head`, allow up to 32 explicit `--fixture PATH=SHA256` pins.
Read exact regular, non-executable blobs at that commit, each up to
256 KiB of UTF-8 text without NUL. Allow `.json`, `.txt`, `.csv` and
`.order` outside hidden directories and the excluded build trees. Reject
recognized build manifests and links. Apply the existing 1,000-file
and 8 MiB execution limits to the combined input.

For example, after reviewing the data in a trusted base commit, supply
`--fixture tests/rates.json=$approved_digest` alongside the revision.
An edit to rates in the candidate must fail the pin check until reviewed.
Keep fixture approval outside the candidate. Treat the guest as able
to read every staged file. Never supply credentials or acceptance oracles.

## Evidence

Use the [fixed Python harness](0009-python-projects.md) twice per file,
in fresh guests. Unittest checks the module's resolved path and class
ownership. Pytest receives an absolute guest file path and checks each
collected item's location. Hooks and imported helpers can still run.
The guest returns counts and digests only. Require a digest of the target,
framework, import root and fixture hashes so older workers cannot silently
substitute global discovery. Refresh the worker harness in a disposable
VM image before using this command there.

The v1 JSON includes `snapshotId`, optional `headCommit`, `selectionId`,
`image`, `backend`, `framework`, optional `pythonRoot`, `minTests`,
`fixtures`, `tests` and overall `status`. Each file has a status and
two observations. A null observation means no valid result. Names,
assertions and logs stay in the guest. The selected file paths are
operator inputs and appear in the report.

- Exit 0 requires identical collections with at least `--min-tests`
  tests per file (default 1), no skips and no failures on both attempts.
- Exit 1 requires complete observations and a reproduced failure with
  identical failing IDs in at least one file.
- Exit 2 covers missing observations, changing results, skips and
  insufficient collection. This takes precedence over other file statuses.
  Invalid inputs and unstable snapshots exit 2 without a report.

The framework shares a process with untrusted tests. A project can fake
results. These observations cannot prove assertion quality, satisfy an
acceptance requirement or replace full-suite replay, challenge, quarantine
or repair gates. [ADR 0097](0097-agent-test-results.md) adds opt-in MCP rechecks of an approved report.

## Checks and rollback

Run the sandbox and Python suites in AGENTS.md. Check stale inputs,
wrong pins, missing fixtures, dirty checkouts, empty and skipped tests,
changed IDs and assertion failures. Remove the CLI entry and guest
extension together to roll back. Ordinary discovery and report formats
remain compatible. No persistent state changes.

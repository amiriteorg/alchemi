# ADR 0139 — Disposable programs for selected integration tests

## Context

Some Python tests create a shell command in a temporary directory, grant
it executable permissions and call it in a subprocess. The standard
guest keeps `/tmp` non-executable. These tests can fail at a permission
check before they reach the behavior under review.

## Decision

An operator can add `--generated-helpers` to a single-file `run-tests`
command with Docker, an exact full commit ID, matching snapshot,
`--diagnose` and an external [input manifest](0095-test-input-manifests.md).
Reject moving refs, other backends, multiple files and original-test replay.
A paired fixture probe uses the same profile in both groups. The manifest
cannot request execution privileges. Existing [image tools](0106-image-tools.md)
still require their own pins and image checks.

Use the [workspace runner's](0072-nightly-workspaces.md) separate 16 MiB
executable tmpfs at `/fixtures`, with mode 0700, nosuid and nodev. Set
`TMPDIR` there and check the mount and Python's chosen directory before
exposing project imports. All guest code can write and execute programs
there. Review the selected sources, image and fixtures first. Never put
credentials or host paths into a test image. Keep the read-only root,
non-root UID, no network, no host mounts, ordinary noexec `/tmp`, one CPU,
512 MiB, 64 processes and 64 KiB reply limit. Discard each guest after
one attempt. Programs created outside this directory can still fail.

Allow 60 seconds inside this integration profile for subprocess-heavy
suites, with an independent 66-second host deadline. Ordinary and image
tool profiles keep their original limits. Launch errors, timeouts, missing
or inconsistent evidence and skips leave the result unverified.

## Evidence and agent boundary

Bind `generated-helpers/v1` into both selection digests and require the
guest to return the matching ID. Only opted-in reports emit
`generatedHelpers: true`. Preserve the two independent attempts and
original verdict rules. Compare the same tests and inputs without the
flag. Outcomes can also depend on time limits, so investigate a change
before attributing it to permissions.

MCP can summarize the operator-pinned report with no recheck candidate.
Agent replay, scheduled execution, test challenges, input-impact runs and
strengthening cannot inherit this permission. Static input review can
still compare pins. A successful selection proves neither a full suite
nor a repair. Older readers may reject the additional field. To roll back,
remove the flag and regenerate reports before reverting the binaries.

Run the 0106 suites and the selected MCP tests. Check an actual generated
command, the restricted control before and after, identical collection,
separate selection IDs, invalid flags and rejected agent executions.

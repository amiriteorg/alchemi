# ADR 0193 — Compare temporary helper execution in selected tests

## Problem

A test can start a generated program indirectly and then fail an assertion
about its output. The original [helper profile](0139-generated-helpers.md)
changes the temporary directory and the deadline as well as permissions.
Two aggregate counts can also hide different failing cases.

## Decision

An operator may use `run-tests --compare-generated-helpers` for one
reviewed Python test file. Require Docker, a full commit ID, a matching
planned snapshot, a pinned local image, diagnostics and an external input
manifest. Exclude individual helper runs, fixture probes, prior inputs,
original test replay, regression replay and image or memory comparisons.
Existing commands and approvals keep their original meaning.

Use the same committed bytes and two fresh guests per setting. First
mount a non-executable 16 MiB tmpfs at `/fixtures`, then repeat with the
executable mount from 0139. Both groups use that directory as `TMPDIR`,
one CPU, 512 MiB, a 60-second test alarm and a 66-second host deadline.
Keep the non-root user, read-only root, no network, no host mounts,
non-executable `/tmp` and 64 KiB reply limit. The fixed Docker stages
select the mount and guest mode. Check the directory, mount flags and
request before exposing project imports. Bind the mode and deadline
profile to the host selection and guest digest.

**All project code in the second group can write and execute programs
in this directory.** Review the image, tests, imports and inputs first.
Keep secrets out of the image and manifest. A project can inspect the
mount and influence its own results. This measures sensitivity to the
environment. It cannot prove the reason a particular test failed.

## Evidence

Return a v1 `pythonHelperComparison` with `helpers.before` set to
`noexec`, `helpers.after` to `exec` and `helpers.deadlineSeconds` to 60.
Bind the ordered selections and full commit with the distinct
`python-helper-comparison/v1` domain. Preserve both groups and the
[private case matching rules](0176-python-image-comparison.md). Export
only transition counts. Missing observations, inconsistent collections,
insufficient cases or skips leave the comparison unverified (exit 2).
Complete runs with a failure in either group return 1, even if the second
group passed. Only two clean groups return 0. No result verifies a patch.

The [read-only agent reader](0178-python-comparison-evidence.md) checks
the paired settings, common image, manifest scope, attempt consistency,
case totals, comparison ID and local snapshot. The operator remains
responsible for provenance. Only complete recovery earns
`helper-recovery` advice. Keep ambiguous locations in the grouped
diagnostics and never infer execution rights from a report.

## Verification and rollback

Run the 0139, 0177 and 0178 suites. Check rejected combinations, equal
deadlines, both mount modes, a generated command, an unchanged passing
case, an insufficient collection and malformed reports. Omit the option
and remove the corresponding report pins before reverting CLI, guest
and reader together. Existing readers may reject the new kind.

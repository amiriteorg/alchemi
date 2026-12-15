# ADR 0177 — Recheck selected Python tests at a second memory limit

## Context

A test may see a nonzero subprocess exit when the guest runs out of
memory. An assertion location alone cannot establish what happened.
Changing images can also change the tool, interpreter and dependencies.

## Decision

Add a distinct opt-in `run-tests --compare-memory MIB` mode. Reuse the
[two-group comparison](0176-python-image-comparison.md) with one immutable
Docker image and the same full commit, planned snapshot, manifest, test
file, framework, minimum and diagnostics. Require either 1024 or 2048
MiB as the second limit. Never choose or escalate the budget automatically.
In both groups use one CPU, no swap, a 120-second guest alarm and a
126-second host deadline. Keep other isolation and output limits.
Exclude image comparisons, fixture probes, generated helpers, prior
inputs and original test replay. Bind each limit and deadline into
the selection ID and guest digest.

Run a fixed supervisor inside each disposable guest. It reads no
repository files and passes stdin directly to the existing test program.
Before launching it, verify the private cgroup v2 root, expected
`memory.max`, zero `memory.swap.max` and valid local event counters.
Sample again after the test program exits. Only the fixed limit and
an event label accompany the bounded test reply. Discard child output
on abnormal exit. Missing child evidence can never establish a pass.
The supervisor adds some memory overhead to both groups.

## Contract

The version 1 `pythonMemoryComparison` receipt binds the ordered
selections and commit in a separate comparison ID. Preserve both
per-file observations and the private case matching rules from 0176.
The `memory` object records the deadline, the two limits, two events
in attempt order per limit and a host assessment.

- `quiet` means neither local counter increased. `oomKill` requires
  increases in both `oom` and `oom_kill`. A single increase is
  `partial`. Missing, invalid or decreasing samples are `unavailable`.
- Require matching, quiet observations or two kills accompanying
  repeated failures. Other combinations keep the comparison unverified.
  A skip, insufficient collection, changed suite, missing test reply or
  inconsistent test outcome also returns 2.
- Report `passedWithMoreMemory` only for repeated baseline failures
  with two kills followed by two clean passes on the identical suite.
  Retain exit 1 for the original failure. Two clean passing groups give
  `passedAtBothLimits` and exit 0. Otherwise report `inconclusive` and
  retain exit 1 for complete, repeatable failures or 2 for unverified.

An event can involve any process in the guest. The project can
influence both memory use and reported results. Keep receipts private,
investigate the observed failures and never infer process identity,
causality, an approved budget or repair proof.

## Verification and rollback

Run the 0176 suites with private cgroup v2 support. `make check-python`
includes counter fixtures and live checks for both larger limits,
misleading assertion text, skips and unchanged passes. Check the sandbox
arguments, isolation restrictions, supervisor frames and assessments.
Omit the option for ordinary runs. Revert CLI and sandbox together.
Existing image comparison receipts and worker approvals stay unchanged.

# ADR 0057 — Locate the earliest repeated failure in local Git history

## Context

A branch can introduce a regression, revert it and introduce it again.
Checking only the two commits around a binary search boundary can miss
the earlier failure. Missing dependencies and changes to a test suite can
also look like a regression.

## Decision

Use `alchemi bisect` with a trusted external JSON contract, one selected
outcome and two locally available commits. Follow at most 32 first-parent
steps from the bad tip to the good ancestor. Resolve both before probing
and check them and the expanded contract again before emitting evidence.
Use [Git review](0038-local-git-review.md) to read blobs. Neither the worktree
nor the index supplies project files. Do not fetch, switch branches, modify
the index, install packages or run candidate commands on the host.

Run the selected check twice per visited commit using the configured
[isolated runner](0048-sandbox-runners.md). Keep expected answers on the host.
Each probe records a digest of the runner identity, contract and selected
runtime files. Require agreement across attempts and across repeated snapshots.
A call can report an output, error class, input mutation or performance
failure. HTTP steps require passing predecessors and an observed response
mismatch below 500. A failed journey with blocked requests or page errors
is inconclusive. Native suites must collect the same nonempty set of tests,
skip none and reproduce the same set of failed IDs at every failing probe.
Use [trial digests](0056-original-tests.md) and omit assertion text, test names,
raw values, routes, page content and logs.

Probe the good endpoint first and require two passes. Then require two
failures at the tip. Narrow by midpoint and fill every unvisited gap
before the earliest observed failure in chronological order. Stop once
the whole earlier prefix passed, or as soon as evidence is inconclusive.
A range of 33 commits costs at most 66 attempts. A single attempt can
require several guests for scaling or browser controls.

## Evidence and limits

Version 1 JSON lists the history oldest first and probes in execution order.
Only `located` returns `firstBad` and its immediate predecessor `lastGood`,
with exit 0. Exit 2 covers inconsistent endpoints (`good-failed`, `bad-passed`),
unusable samples (`incomplete`), disagreement (`unstable`), collection drift
(`suite-changed`) or a different failure (`failure-changed`). These verdicts
leave both commit fields null. Invalid requests and Git errors exit 2
without a report.

Agreement is at the level of the selected signal. Two different wrong values
can share that signal. A native test can change its assertions without changing
its identity. Prefer independent cases and review the diff before assigning
cause. Merge commits are evaluated along the first parent only. Two samples
cannot rule out intermittent behavior.

The opt-in MCP tool accepts only a test key. The operator fixes full endpoint
IDs, contract path, image and engine at startup. The server validates the
reported probe order, endpoints, suite counts, digests, status and exit code.
Git ancestry and execution remain the responsibility of the trusted CLI.

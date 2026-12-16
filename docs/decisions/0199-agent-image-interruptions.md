# ADR 0199 — Connect agents during monitor image interruptions

## Context

A connected agent can already read an [image observation](0157-image-inventory.md).
The [setup probe](0144-agent-setup.md) rejected the same handoff when a
new agent tried to connect. That hid both the operator action and the
results that other jobs had produced.

## Decision

Allow setup for a fresh, matching handoff when the standalone reader
reports exit 2 and a validated image observation accounts for the missing
results. Check the original generation, project, commit, receipt pins and
affected roles before and after the live stdio probe. Require both MCP
views to agree on warnings and contract status. Keep the existing checks
for every available result and reject unrelated gaps.

For an interrupted contract, require the digest-bound review-stage record
with a null head and a timestamp between the brief and publication.
For an interrupted selection, integration, isolation or Rust job, require
the pending state and absence of the corresponding receipt. A missing
selection or contract can also prevent a challenge. A missing integration
can prevent isolation. Reject contradictory evidence for dependent jobs.

Image inventory cannot establish the cause of a failure. Keep the
incomplete queue status and warn on stderr. A successful setup yields
read-only settings. No Docker access, automatic image restoration, test
execution or new approval follows from the observation. An available
Rust result or selected test suite still needs independent approval.
After recovery, repeat setup for newly available suites that require it.

## Verification and rollback

Run the setup and monitor suites with local images, including both
inventory states, interrupted and altered receipts, a separately approved
Rust result and a connected client across recovery. To roll back, restore
the previous trusted setup build. The worker and handoff format are unchanged.

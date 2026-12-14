# 0123. Diagnose workspace differences before a nightly run

## Problem

A nightly review can stop with no test evidence when its selected files
change. The [worker diagnostic](0114-workspace-drift.md) can count changed
hashes for a complete inventory. It cannot describe removed pins, new
metadata or the inputs affected by a generic failure on an older worker.

## Decision

Add an independent read-only command. Require a full locally available
Git commit, absolute external regular plan file and previously recorded
SHA-256 of its exact bytes. Validate the v1 plan and its pinned image ID.
Use the [existing Git selection and limits](0072-nightly-workspaces.md)
with three explicit modes.

- Enforcement still rejects missing pins and unknown metadata before
  checking hashes or executing anything.
- Discovery still requires every explicit include when making a plan.
- Review inventories all visible metadata and the approved extras that
  still exist. Compare the union by path and count additions, deletions
  and byte changes. New unselected extras are outside the comparison.
  A rename appears as removal and, for discovered metadata, addition.
  Invalid or linked inputs and exceeded bounds prevent a report.

Exit 0 on a match, 1 for differences and 2 for an invalid or unavailable
comparison. A v1 report binds the commit and approved plan digest. The
operator may request private path details in deterministic order.
No command writes an updated plan, installs an image or runs a project
as part of review. Matching hashes cannot attest to image contents,
the correctness of the plan or the behavior of the commit.

## Agent boundary

Configure the absolute plan path and digest at server startup alongside
the inbox. Invoke the CLI on each read at the brief commit without a
socket or path detail flag. Reject unexpected fields, wrong identifiers,
impossible counts and inconsistent exit codes. Withhold summaries on
stale or future-dated scans. Compare with scheduled plan evidence when
available. If the two disagree, keep the worker evidence, omit the
independent comparison and add a warning.

The independent counts can coexist with a generic unavailable test result.
They do not establish why a specific worker stopped. Preserve the warning
and expose no passing tests from a matching plan. Agents receive fixed
advice and counts only. Keep the approved plan in trusted local storage.

## Checks and rollback

Run the [0114 suites](0114-workspace-drift.md) and the CLI review tests.
Exercise a changed extra, deleted config, nested manifest, changed lockfile,
rotated plan, symlink, conflicting counts and a stale scan. Check both
agents and CLI against a real reviewed commit. Remove the optional MCP
arguments and stop invoking workspace-review to roll back. The scheduled
worker and existing plan and receipt formats are unchanged.

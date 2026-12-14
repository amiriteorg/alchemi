# ADR 0140 — Reviewed plugin files in selected Python tests

## Context

A test of a plugin installation can fail when the guest only has Python
and ordinary fixtures. Copying an entire hidden directory can expose
private configuration. Resolving a checkout link can read uncommitted
files or leave the repository.

## Decision

Accept an optional `packageFiles` path to SHA-256 map in the external
[v1 manifest](0095-test-input-manifests.md). Require Docker, a full commit
ID, a matching snapshot and `--diagnose`. Reject original-test replay.
Read the exact Git tree entries and hash the raw blobs. Require distinct
roles, lowercase hashes, UTF-8 without NUL, at most 32 package entries,
512 bytes per path and 64 KiB per blob. Count these against the existing
512 pins and 2 MiB non-Python budget.

- Accept JSON objects with unique keys at `.claude-plugin/plugin.json`,
  `.claude-plugin/marketplace.json`, `.codex-plugin/plugin.json` or
  `.agents/plugins/marketplace.json`, optionally below visible directories.
- Allow visible `.js` files under a directory called `fixtures` or ending
  in `-fixtures`. These and the JSON files must have mode 100644. Tests
  and scanners can interpret their contents. Review all inputs first.
- Only a root `skills` blob with mode 120000 can be a link. Its exact text
  must be `<dir>/skills`. The directory must be visible, distinct from
  `skills` and use only ASCII letters, digits, underscores or hyphens.
  Require a matching `<dir>/skills/<name>/SKILL.md` fixture. Stage files
  first, verify the digests and real directory, then create the relative
  link in the disposable guest. Never follow the checkout link.

Both sides bind the paths, content hashes and `package-files/v1` role to
the selection. No execution rights change. The [temporary program
profile](0139-generated-helpers.md) remains a separate opt-in. Timeouts,
missing evidence and skips still leave behavior unverified.

## Compatibility and checks

Emit the new group only for selections that use it. Static input review
reports separate match, change, missing and invalid counts. Only
`--show-paths` discloses paths there. MCP can display the pinned report.
Block agent replay, scheduled execution, challenges, strengthening and
input-impact runs from adopting it. Older strict readers may reject the
new field. Omit the group and regenerate evidence before rolling back.

Run the 0139 suites and CLI test_inputs and test_input_review. Compare
the same committed suite with and without the pins, change the checkout,
and check stale hashes, wrong modes, unsafe targets and malformed metadata.

# 0037 · Verify a combination of review suggestions

Accepted

## Context

A generated change can miss several requirements. Two suggestions may fix
different failures so neither passes the [repair gate](0007-verified-repairs.md)
alone. An unrelated change can also slip into a passing patch. Operators
need to see which examples depend on each selected edit.

## Decision

Extend [single suggestion verification](0031-review-suggestions.md) with
two to four explicit `--suggestion` arguments. Keep the existing single-ID
report unchanged. Require both pins, the same operator-provided review
exports and the same eligible source ranges as the single-ID path. No
checkout writes, new dependencies or remote requests are needed.

1. Resolve each distinct ID once. Reject intersecting inclusive ranges in
   the same file. Apply replacements in descending line order per file to
   the original snapshot. Preserve the final newline and reject edits
   that cancel out. Round-trip the combined diff through the existing
   four-file, 64 KiB canonical patch check.
2. Reproduce the baseline failure. Require two complete passing audits
   with the same modified snapshot, coverage, image and test identities.
   Keep the full set of project checks, requirements and local rules.
3. Rebuild the original snapshot with all but one comment applied.
   Repeat for each comment. Require distinct snapshots for the original,
   candidate and each omission. Audit each omission twice, even if the
   first one passes. Check the original files after every run and the
   imported review bytes again before returning the result.
4. Use the same comparison keys as [test challenges](0008-test-challenges.md).
   A required edit has a nonempty, repeatable set of mismatches drawn
   entirely from the original mismatches. Every failing example in the
   omission must have a concrete comparison. A timing miss, a failed
   import or a crash by itself cannot support the claim. Project tests
   may fail alongside a matching comparison if that stage already failed
   in the original. Its status must repeat. Require complete checks and
   the original suite identity. Project tests are optional when the
   contract and manifest declare none.
5. If both omission runs pass, classify that edit as unnecessary for
   this combination. Reject the patch. Inconclusive evidence takes
   precedence over a redundant edit. Release a patch only if every
   selected edit is required. Never automatically drop an edit and
   release an untested subset.

## Interfaces

The additive v1 mode `suggestions` returns the selected previews in
request order, the review ID, and the canonical combined `submissionId`.
Each preview retains its individual `diffId`. The combined attempt uses
the combined fingerprint. The `originalMismatches` list and `omissions`
appear when populated. Each omission names a comment, two runs and a
status. Runs expose snapshot and optional suite IDs, project checks,
validity, failure and mismatch keys. Only explicit verified CLI patch
output contains source. Review comments remain open.

Exit 0 means verified, 1 means rejected, and 2 means invalid input or
incomplete evidence. Ordinary candidate failure stops before omission
checks. A complete evaluation costs three audits plus two per comment,
at most eleven. Use the same sandbox limits per audit.

For MCP, explicitly add `--enable-review-sets` to `--enable-review-repairs`.
The separate `alchemi_verify_suggestions` tool accepts only the latest
failed snapshot and review IDs plus a bounded list of comment IDs. The
server compares previews, target files, baseline outcomes, checks, suite,
candidate and repeat, distinct omission snapshots and verdicts. The
CLI remains responsible for hashing and applying source bytes in memory.

## Limits and rollback

“Required” refers to the observed behavior when one edit is removed from
this combination. The same case may fail for different reasons. This
procedure cannot establish a globally minimal patch, prove that every
line is necessary or exclude flaky behavior. Manually review the diff
and rerun external checks. Remove the MCP flag and select one comment
per invocation to use the previous behavior.

Verify with `cargo test --locked -p alchemi-cli --test suggestions`,
`make check-suggestions check-mcp check-review-challenge check-repair check-browser check-node-tests`
and the [pricing walkthrough](../../README.md#verify-several-review-suggestions-together).

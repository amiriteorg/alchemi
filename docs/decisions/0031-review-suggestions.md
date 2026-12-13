# 0031 · Verify a single inline review suggestion

Accepted

## Context

A proposed change can fix one requirement and break another while the
project tests pass. [GitHub review comments](https://docs.github.com/en/rest/pulls/comments)
carry the revision, side, line range and body. A
[suggested change](https://docs.github.com/en/pull-requests/how-tos/review-pull-requests/commenting-on-a-pull-request)
provides a concrete edit to test. The export can be edited locally. Author
labels do not authenticate the reviewer or establish correctness.

## Decision

Keep [review imports](0017-review-inputs.md) advisory. When the operator
requests `audit --suggestions`, parse the same validated GitHub bytes for
a single literal replacement per comment. Recognize an unindented opening
line of three backticks followed by `suggestion`, then one or more lines
with some non-whitespace content and a bare closing fence. Normalize CRLF
in the body. Ignore blocks with extra fences, tilde fences, HTML comment
openers, NUL or lone CR. Do not interpret prose, execute Markdown or accept
offsets. Limit code to 64 KiB including the separator before the closing
fence. Reject more than 32 blocks or more than 64 MiB of preview target
bytes counting each proposal separately.

The CLI replaces the inclusive right-side range of LF source in memory
and preserves the final newline convention. Apply existing path, file type,
test exclusion and canonical patch limits. Skip unsupported or unchanged
edits in the preview. Keep the comment visible. Each available entry in
`reviewInputs.suggestions` contains a decimal string `commentId`, normalized
source label, path, start and end lines and the canonical `diffId`.
No body, code or diff is displayed.

Require `repair --suggestion` to select one ID with both `--snapshot` and
`--review-id`. Rebuild the edit from the pinned export and project bytes.
Reject stale inputs and unavailable IDs. Forbid a simultaneous submitted
patch. Use the existing [repair gate](0007-verified-repairs.md) to reproduce
the failed behavior and require two passing candidate audits. Recheck
review inputs before returning evidence. Never mark a review resolved or
apply stale external diagnostics to changed code. The optional CLI patch
output contains source and is available only on verification.

The repair report records the selected proposal, review ID and canonical
submission ID. Offline HTML shows original, candidate and repeat outcomes
for all repair modes. An absent repeat remains unverified. In MCP the
operator must opt in separately at startup. Bind the only allowed selection
to the latest failed audit, its review ID, listed proposal and baseline
outcomes. Never accept a path or patch from that tool's caller.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test suggestions`,
`make check-suggestions`, `make check-repair`, `make check-review-challenge`,
`make check-mcp` and `make check-browser`. Exercise the
[synthetic example](../../README.md#verify-an-inline-suggestion) and check
the reports offline. Coverage is limited to declared requirements and local
rules. The feature adds no storage or dependencies. Omit the opt-in flags
to restore the previous workflow.

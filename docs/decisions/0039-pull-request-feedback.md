# 0039. Pin both Git commits and publish a single optional PR summary

A reviewer must be able to reproduce the change after the runner has moved on
to a different branch. Local edits, generated output and changes made only on
the target branch must stay out of PR feedback.

## Local contract

The CLI still compares a base commit with the working tree by default. An
explicit `--head` selects a second local commit. The existing bounded blob reader
supplies both snapshots. The candidate cannot choose the rule configuration.
For execution, require a trusted external JSON contract outside the checkout
and the existing pinned sandbox. Recheck the contract after each evaluation
and resolve both revision names again before output.

The optional `--merge-base` flag requires `--head`. Use the single best common
ancestor as the comparison base. Refuse missing or ambiguous ancestry. Provide
complete local history, a trusted Git environment and a stable object store.
No fetch, checkout, project installation or candidate script runs on the host.

JSON version 1 adds `headCommit` only for an explicit head and `targetCommit`
only for a merge-base comparison. The existing `baseCommit` always identifies
the snapshot actually compared. Working-tree consumers including MCP keep
the same keys and exit codes. Text and HTML identify the chosen head too.

## GitHub boundary

The standalone Node adapter consumes one invocation of the trusted release
binary. No new dependencies are needed. It passes only PATH to the child,
selects the merge base mode, and checks the requested tips, image, report
version and exit code. It refuses to use a report file from the checkout.
The release binary is trusted to produce genuine evidence. Keep it, the
adapter, PATH, Git configuration, contract and local runner under operator
control. Use an isolated job with a trusted checkout process. Never execute
a PR's copy of this tool with publication credentials.

By default the adapter only prints Markdown. Explicit publication uses
GitHub.com over HTTPS with redirects disabled. The operator supplies a
dedicated user token scoped to the intended repository. Installation tokens
and automatic workflow tokens are outside this user-identity protocol.
Do not place tokens in a command, job output or candidate environment.

The public summary includes commit IDs, file paths and lines, built-in rules
and guidance, affected test paths, case and check identifiers and statuses.
Keep secrets out of those names. The summary omits source, raw evidence,
contract examples, command output and GitHub error bodies. Escape path
components separately from displayed code. Show at most ten findings and
eight entries in each other list. Use the local report for details.

Check the open PR number, repository and both tips before analysis, immediately
before publication and after a write. Search up to ten pages of 100 comments.
Only update a single marked comment owned by the authenticated user. Refuse
ambiguous ownership or a full tenth page. Skip an identical update. Use a
20-second timeout and a 12 MiB limit per API response, and a 16 MiB CLI
output limit. Failures exit 2 without retrying a write.

GitHub discussion comments have no atomic compare-and-set on the head SHA.
Serialize jobs per PR. A push or network failure during a write can leave a
stale comment. Check the linked commit and rerun with the latest pair.
Existing comments from another account are never adopted.

## Verification and rollback

Run `make check-review check-mcp check-github-review`. The latter runs the real
CLI on temporary Git repositories and exercises publication using an in-process
simulated API. It needs no account or external write. Rehearse locally with
the offline example in the README. Enable publication separately in trusted
automation. No workflow is installed by this change.

Remove `--publish` and revoke the job credential to stop posting. Existing
comments remain. Omit the new CLI flags to return to working-tree review.
No schema migration, webhook registration or background process is required.

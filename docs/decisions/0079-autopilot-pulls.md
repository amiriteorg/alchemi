# ADR 0079 — Read-only open PR review in Autopilot

## Decision

Allow the operator to select individual projects for [PR review](../../README.md#review-open-pull-requests)
during an ordinary [owner scan](0064-github-organization.md). Preserve
the default branch inventory, pin retention and existing worker schedule.
Default installations make no extra requests. No webhook, new service,
project configuration or write token is needed.

## Selection and evidence

1. Require one to ten unique selected repository names to opt in. Reject
   list mode and runtime settings. Missing, excluded and previously
   pinned replacement repositories produce incomplete PR coverage.
2. Use GitHub's [open PR list](https://docs.github.com/en/rest/pulls/pulls#list-pull-requests),
   including drafts. Reject duplicate numbers or IDs, unexpected state,
   wrong base repositories, pagination and invalid heads. Bound the total
   to ten reviews in selection order. Withhold an entire project when
   it cannot fit in the remaining budget. Other projects may still fit.
3. Resolve each distinct [target branch](https://docs.github.com/en/rest/branches/branches#get-a-branch)
   by name. A PR can retain an earlier base SHA. Ask GitHub to
   [compare the two exact tips](https://docs.github.com/en/rest/commits/commits#compare-two-commits).
   Require a matching comparison URL, base and a common ancestor with
   commits to review. A missing comparison or a branch already contained
   in the target yields incomplete evidence. Trust GitHub for ancestry.
   Fetch only the PR head and merge base by ID from the selected base
   repository. Never follow a fork URL. A missing object stays unavailable.
4. Use the existing static nightly inventory on the head and the committed
   CI comparison with common base rules. Check both JSON and SARIF bundles
   and their snapshot relationship. Require a complete comparison before
   writing a private [agent brief](0067-agent-inbox.md). Keep repository
   content, branch names, PR titles, comments and descriptions out of the
   summary and agent instructions. Do not execute candidate code, publish
   a comment, move refs or mark a suggestion verified.
5. Read the target tips and the list again after each nonempty project.
   If a tip, PR identity, draft status or membership changed, discard the
   staged results for that project. The reads are sequential. They cannot
   detect transient or subsequent changes. Use the recorded revisions,
   check the current PR before acting and never rely on a partial run.

## Operation

The optional v1 summary extension records projects and requests, target,
head, merge base, inventory verdict, comparison counts and paths under
`pulls/repo-ID/pr-NUMBER/`. The comparison exit code counts new findings.
An unavailable project or review forces exit 2. A PR error can raise the
worker exit without discarding independent default branch evidence.
A completed scan may therefore require attention even with clean PRs.
Only read finished scans through the worker's current report pointer or
after one-off process exit. Protect the entire report directory.

Each project adds a list read, a second read if nonempty, two reads per
distinct target and a comparison per PR. Allow for GitHub limits, temporary
disk use and additional shallow fetches. The normal transport deadlines,
credential separation and [worker retention](0066-autopilot.md) apply.
Reinstall without the extra flags to roll back. Deploy the new
`tools/github-pulls.mjs` alongside `tools/github-org.mjs`, including
in any manually copied operator tool directory.

Run the ADR 0066 suites, the installer on Linux and two worker cycles.
Test changed tips, stale base information, incomplete and oversized lists,
unavailable snapshots, a replaced repository and a clean default branch
comparison alongside PR findings.

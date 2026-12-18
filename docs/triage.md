# Review an organization offline

Build a private review inbox from a [scheduled checker](checker.md) run.
It reads the full static inventories, including security flags and
partially parsed projects. The small queue reserved for issue creation
would leave most findings out.

## First review

Run from a trusted Alchemi checkout with Node 22 or later. Use a new
private directory outside the reviewed projects. The checker needs Git,
the built CLI and GitHub access. Triage itself runs offline.

```sh
umask 077
root=$(mktemp -d)
node tools/alchemi-checker.mjs --org amiriteorg --repo trigon --output "$root/current"
node tools/triage.mjs --run "$root/current" --output "$root/inbox"
printf '%s\n' "$root/inbox/index.html"
```

The checker exits 1 when it finds work. In a script that stops on error,
capture its status before running triage. If it exits 2, inspect coverage
and keep the job incomplete even if other checks pass.

Open the printed file locally. Start with **Coverage**. Check the
repositories, collection time and commits against your intended scope.
Inspect **Security** privately. These are static web flags and can include
test fixtures. Separate secret scans, dependency scans, runtime tests and
pull request deltas are outside this report.

Select a group to review all line occurrences and a suggested verification
step. For complete non-security groups with usable locations, **Copy agent
task** prepares a single-project handoff. Check the destination and current
commit before sharing. Treat repository names and paths as untrusted input.
The dashboard never submits an issue, authorizes execution or merges a PR.

## Set a CI gate

Keep the previous checker output on trusted storage. Choose an earlier run
with the same selection. For example, to flag increased security counts:

```sh
node tools/triage.mjs --run "$root/current" --previous "$root/previous" \
  --fail-on new-security --output "$root/compared"
```

| Policy | Matches |
| --- | --- |
| `blocker` (default) | Every current blocker |
| `security` | Every current `alchemi.security.*` web flag |
| `any` | Every current static finding |
| `new-blocker`, `new-security`, `new-any` | Positive count changes for the corresponding policy |

Exit **0** means the selected policy has no matches. Exit **1** means it
matched. Exit **2** takes precedence for invalid evidence, incomplete
current inventories or lost repositories. A new-only gate also requires
an earlier complete inventory and usable grouping paths for every project.
An error can prevent output entirely. Never fall back to yesterday's files.

The dashboard counts individual findings in its tabs and groups in its
results list. Comparisons match numeric repository ID, rule, priority
and path. A line shift preserves a group. A file rename can look like
a decrease and an increase. A replacement at the same count can be
invisible. Treat decreases as review leads. Confirm fixes independently.
Collection order does not establish Git ancestry or comparable scanner
versions. Pin the checker, rules and selection outside reviewed projects.

## Require repositories and a fresh run

A comparison cannot detect a project left out of **both** scans. Keep a
private file outside the reviewed projects with your independently checked
GitHub repository IDs. Use the repository API's numeric `id`, not the node
ID or an array position. Replace these examples with your own values.

```json
{
  "version": 1,
  "org": "example",
  "maxAgeHours": 26,
  "repositories": [
    {"id": 101, "name": "api"},
    {"id": 102, "name": "web"}
  ]
}
```

```sh
node tools/triage.mjs --run "$root/current" --expect "$root/required.json" \
  --output "$root/checked"
```

This works on the first scan and with any previous run or policy.
Supply 1–50 unique positive integer IDs and distinct names, ignoring
case. The organization must match. A rename keeps its ID. A new project
at an old name cannot replace a required ID. Other scanned projects
remain subject to the gate. Optionally add a `head` field to any entry
with the expected full lowercase Git commit (40 hex digits). Obtain it
independently when evaluating a particular revision. A different commit
adds a project gap, disables copying that project's tasks and appears
in `coverage.headMismatches` with the ID and expected head. Findings
remain available for the actual scanned commit. An invalid scope
exits 2 without creating the inbox.

Set an integer age limit from 1 through 8,760 hours. The gate checks
`queue.json` generation time against the local clock when triage runs.
Missing required IDs appear in `missing` once, including losses already
detected by comparison. Incomplete inventories retain their original
gap. A future timestamp or age above the limit adds one gap for the
whole run, disables task copying and forces exit 2 even with matches.

With `--expect`, the private JSON adds `coverage.requiredIds`, `complete`
(complete inventories at the requested revisions), `maxAgeHours`, `checkedAt` and
`freshness` (`fresh`, `stale` or `future`). Re-run triage for each decision.
Saved HTML records the decision at that time. A fresh bundle cannot
prove the latest GitHub head was scanned or detect a scheduler that
never runs. Monitor the schedule separately.

## Use the report from another tool

The new directory contains a self-contained `index.html` and a private
`triage.json` version 1. Read `exitCode`, `totals`, `missing` and each
project's `verdict`, `baseline` and `groups`. A group includes the current
`lines`, signed `delta` when comparable and number of policy matches in
`matched`. A missing inventory has a null finding count. Groups gone
entirely appear in `absent` only for comparable projects. Runtime behavior
stays unverified. Keep both files operator-only. They identify projects,
commits and locations. Never put them on a public site or in PR logs.

## Verify the dashboard

Run `make check-github-org` and the full profile. Open a populated report
at desktop and phone widths. With network access blocked, use the keyboard
to search, filter, page through groups and reset the view. Check a missing
project, a zero-result search and a private security group. Confirm no task
copy control appears for security groups. Block clipboard access and verify
the manual copy fallback on a complete ordinary group.

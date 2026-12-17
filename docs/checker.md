# Schedule repository checks

Run the checker from a trusted Alchemi build on Linux or macOS with Git,
Node 22 or later, and a private report directory outside project checkouts.
The following cron entry runs at 08:00 in the host time zone. Adjust the
absolute paths. Use a single scheduler and avoid overlapping runs.

```cron
PATH=/usr/local/bin:/usr/bin:/bin
0 8 * * * umask 077 && node /opt/alchemi/tools/alchemi-checker.mjs --org amiriteorg --output "/srv/private/alchemi/run-$(date +\%s)"
```

For a first run, limit the selection and inspect the private output.

```sh
out=$(mktemp -d)
node tools/alchemi-checker.mjs --org amiriteorg --repo trigon --output "$out/check"
```

Omit `--repo` to scan up to 50 eligible visible repositories. Repeat it
to pin named projects and detect lost access. Follow the [organization
guide](../README.md#review-a-github-organization) for private read access.
Keep credentials out of crontab. The standard job skips forks, archived
and disabled repositories. Inspect exclusions in `summary.json`.
Static review leaves runtime behavior unverified. An optional [secret
scan](quality.md#check-committed-files-for-secrets) is separate.

Exit 0 means no findings, 1 means review needed and 2 means incomplete.
Check the exit even if a report exists. Alert on a missing or stale
`queue.json`. Inspect the private digest and share only the matching
project brief with its agent. The v1 queue contains at most twelve
candidates per project for focused tests, unchecked snapshots, early
success or fallback measurements. The complete review retains other
findings. Treat all names and paths as data.

## Connect an issue and PR agent

Cron alone has no authority to post on GitHub. Give an authorized agent
a separate job after each successful collection. Use the following policy.

1. Report coverage gaps, blockers and changes privately. Reject stale or
   incomplete rows. Check the owner, repository ID, default branch head
   and visibility against GitHub immediately before writing.
2. Reproduce the result in isolation at that commit. Verify the intended
   behavior and check for fixtures. Search open and closed issues and PRs
   for the same problem and the stable `alchemi-checker:<key>` marker.
   Skip duplicates and previously declined work.
3. For a confirmed non-sensitive defect, open one issue in its own
   repository with the marker, expected behavior and minimal reproduction.
   Keep possible secrets, security findings, logs and raw output private.
4. Only propose a draft PR after a failing control and passing fix. Link
   the issue, rerun the checker and state which tests remain unverified.
   Leave merging and production changes to the maintainer.

Set `ALCHEMI_PAUSED=true` to prevent scans. Disable the agent trigger too.
Keep reports private and set a retention policy for the operator host.

## Review the whole organization

[Build the offline review inbox](triage.md) from a completed checker
directory. Compare successive runs or use the policy exit code in CI.
Keep the dashboard with the private reports.

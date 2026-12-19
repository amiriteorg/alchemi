# Run a private GitHub App

Review default branches and selected open pull requests on your own machine.
The job uses a short-lived installation token. It needs no personal token,
public server, webhook or model. It never posts comments or runs project code.

## Register once

Use a trusted Alchemi checkout on macOS or Linux with Git, Node 22 or later
and the [Rust build tools](../README.md#review-a-git-change). Build the reviewer and print
a link to GitHub's [registration form](https://docs.github.com/en/apps/sharing-github-apps/registering-a-github-app-using-url-parameters).

```sh
make build
node tools/github-app.mjs --setup-url --org example
```

Replace `example` with the organization login. For a personal account omit
`--org example`. Printing the link is offline.

1. Open the link. Give the app a unique name. Keep it private to the owner,
   with webhooks and user authorization disabled. Review the settings before
   submitting. Allow read-only metadata and contents. Keep pull requests
   read-only if you want PR review, otherwise remove that permission.
2. Record the numeric App ID. Choose **Install App**, select the owner and
   install on the intended repositories. Record the numeric installation ID
   from the installation settings URL. These IDs are different.
3. Generate an RSA private key in the app settings. Keep the downloaded PEM
   on a trusted host outside every checkout, readable only by the job user.
   Treat it as access to every installation of this app. Never give it to
   the reviewed project, a PR runner or a coding agent.

## Choose the repositories

Create a private directory and move the downloaded key to `key.pem` inside
it. Use a dedicated app and a separate directory per owner. Adapt the IDs
and login below. Run the commands from the trusted checkout.

```sh
umask 077
state="$HOME/.local/share/alchemi-app"
mkdir -p "$state"
chmod 700 "$state"
# Place the downloaded key here before continuing.
chmod 600 "$state/key.pem"
run_alchemi_app() {
  node tools/github-app.mjs --owner example --app-id 12345 \
    --installation 67890 --key-file "$state/key.pem" "$@"
}
run_alchemi_app --init "$state/required.json"
```

Read the draft before scanning. Compare its IDs against your own project
list. Remove any you do not want to scan. Discovery uses metadata access
only and cannot detect an omitted installation. Keep the reviewed file
between runs. Regenerating it on every poll would hide lost access.
The job accepts 1–50 projects. For larger installations prepare separate
[required lists](triage.md#require-repositories-and-a-fresh-run) manually.
Use the same `org` field for a personal login. Treat forks, archived and
disabled projects as coverage gaps if you include them.

## Scan and act

```sh
out="$state/run-$(date -u +%Y%m%dT%H%M%SZ)"
run_alchemi_app --scope "$state/required.json" --output "$out" --pull-repo web
```

Replace `web` with a selected repository name. Repeat `--pull-repo` for up
to ten projects, with ten open PRs total including drafts. Omit the option
for default branches only. A PR comparison uses the merge base with the
current target tip. Default-branch findings and new PR findings stay separate.

| Where to look under the new directory | What to do |
| --- | --- |
| `result.json` | Require this completion record. Check coverage, inventory and PR outcomes separately. |
| `inbox/index.html` | Open offline to filter the default-branch findings. |
| `review/digest.md` and `review/queue.json` | Pick a project and reproduce a candidate using the [checker guide](checker.md#connect-an-issue-and-pr-agent). |
| `review/pulls.md` | Check PR findings and discovery gaps when PR review was requested. |
| `review/pulls/inbox/<repo>/pr-<number>.json` | Give only the matching brief to the project's agent. Recheck the revisions before acting. |

Exit 0 means no findings within the selected checks. Exit 1 calls for review.
Exit 2 means incomplete or unavailable. A missing completion record always
means unavailable, even if a partial directory survived interruption.
Static review leaves runtime behavior unverified.

For recurring scans put the function and scan command in a private script
with a fixed working directory and trusted PATH. Use one scheduler and a new
output directory each time. Monitor exit codes and missed runs independently.
Use [offline triage](triage.md) on the `review` directories for comparisons
and to recheck age. A saved dashboard does not update itself.

## Recovery

Set `ALCHEMI_PAUSED=true` to prevent new authenticated runs. On a failure
check file ownership, clock, installation permissions and repository IDs.
Use fresh output and retry after branch movement. Split long runs if the
token expires. The job attempts [token revocation](https://docs.github.com/en/rest/apps/installations#revoke-an-installation-access-token)
even after a review error. After an interruption or failed revocation assume
a token may remain active until expiry. Suspend the installation and rotate
a compromised key through GitHub. To remove the integration, stop its
scheduler, uninstall the app and revoke the key. Existing [Autopilot](../README.md#install-autopilot)
jobs run independently.

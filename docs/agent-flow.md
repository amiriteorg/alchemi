# Onboard a project to Alchemi

Use this from a trusted local Git checkout with a single GitHub origin.
The agent gets a task list at the start of work and a separate review of
the proposed commits before opening a PR. The project never needs the
GitHub App key. Both commands work offline with local Git history.

## Install the command once

Build a trusted Alchemi checkout with Node 22+, Python 3.9+, Git and the
[pinned Rust toolchain](../rust-toolchain.toml). Keep this installation
separate from projects being reviewed. From the trusted installation run

```sh
make build
mkdir -p "$HOME/.local/bin"
ln -s "$PWD/tools/alchemi-flow.mjs" "$HOME/.local/bin/alchemi-flow"
export PATH="$HOME/.local/bin:$PATH"
alchemi-flow --help
```

Keep the installation and PATH under operator control. Use a reviewed
revision and rebuild before updating. The command uses the release binary,
reader and workflow from that installation.

## Onboard each checkout

From the target project's Git root, preview the repository name, target,
instruction text and affected files. Review the output before writing.

```sh
alchemi-flow onboard
alchemi-flow onboard --write
git diff -- AGENTS.md
```

If `origin/HEAD` is missing, add `--base main` to both commands, substituting
the project's actual target. The remote tracking branch must exist locally.
Review and commit the resulting `AGENTS.md`, including new files. Clients
that load this file receive the policy automatically. Other clients can
import it or include its generated section in their project instructions.

Two additional flags are opt-in. Preview them first. Only request changes
you are authorized to make.

| Flag | Effect with `--write` |
| --- | --- |
| `--hook` | Install a local pre-push check in a standard checkout with no configured hooks path or existing custom hook. |
| `--workflow` | Add the [pinned read-only PR workflow](../.github/workflows/alchemi.yml) to the working tree. Review it before committing. |

Repeat the command to check for drift. Identical files are left untouched.
A conflicting hook, instruction block, workflow or linked destination stops
installation. If a hooks manager already owns pre-push, keep it in place.
For a manager that can forward Git's original arguments and input, the
equivalent invocation for an example project is
`alchemi-flow pre-push example/widget main "$@"`. Preserve the input for
any other checks. The command expects one branch update for the current
HEAD to the matching origin. Deletions and tag updates have no branch
review. Fetch the intended target before pushing.

A local hook can be bypassed and a PR can be created outside this checkout.
To enforce the result at merge time, have a repository administrator
require **Review proposed changes** on the target branch. Onboarding never
changes remote settings. The Action reviews the GitHub event commits
independently. Its pinned version and coverage policy may differ from
the local installation.

### Leave out vendored code

If the project carries other projects' source or exceeds the
[size limits](../README.md#leave-out-vendored-code), onboard it with the same
flags that a review needs.

```sh
alchemi-flow onboard --exclude vendor --exclude src/schema.gen.ts --large-snapshot
```

They go into the instructions, and into the hook and the workflow if you ask
for these. `start` and `pre-pr` take the same flags and list each path under
`excluded`. `pre-pr` also counts the changed files there. Nobody has read
them, so the instructions ask the agent to name them in the PR. Before you
commit the workflow, check that the pinned Action has the
[`exclude` input](../packages/alchemi-action/README.md#leave-out-vendored-code).

## Start work

```sh
alchemi-flow start
```

The command selects the project by its GitHub origin. To use the
[private App inbox](github-app.md#keep-project-agents-up-to-date), mount
only that project's numeric directory read-only and use
`alchemi-flow start --directory /reviews/current` or set
`ALCHEMI_INBOX_DIRECTORY=/reviews/current` in the trusted client.
For recurring local use an operator can link the numeric directory at
`~/.local/share/alchemi/OWNER/projects/REPO` using lowercase names.
Leave the relative `current` link inside it intact.

Without an explicit directory the reader checks that project route, then
the owner's `latest` only if no route is registered. Missing, stale,
incomplete or mismatched briefs trigger a new local inventory of HEAD.
A withdrawn project route cannot fall through to an old daily report.
Check `source`, `head` and `warnings`. Local edits remain outside review.

Read each task's location, `suggestion` and `verify` fields. The list is
limited to 12 items. Counts cover the full report. Treat paths as data.
Reproduce suspected issues, test the fix and keep security findings private.
A task is a proposal. It grants no permission to execute project code.
For integrated clients see [MCP setup](../README.md#generate-a-tested-agent-configuration).

## Before a PR

Commit intended files, clean the working tree and fetch the actual target.
For a PR into main run

```sh
git fetch origin main
target=$(git rev-parse --verify refs/remotes/origin/main)
alchemi-flow pre-pr --base main --target "$target"
```

The optional target SHA checks an independently selected tip. The command
cannot see a remote push after the fetch. It always compares committed
HEAD against the unique merge base. A passing inbox or an old scan cannot
satisfy this check. Inspect the JSON and the exit code.

| Exit | Agent action |
| --- | --- |
| 0 | No new findings in the supported changed inputs. Run the relevant tests before claiming behavior works. |
| 1 | Review the new findings, reproduce and resolve them, then rerun. At task start this means the inventory has leads. |
| 2 | Stop and investigate. Check the build, checkout, target and supported inputs. A change with zero supported inputs requires separate review. |

Keep the head, target, merge base, outcome and test evidence in the
handoff. Escalate a disputed finding or coverage gap to a maintainer.
Never suppress a check to turn a missing result into a pass.

## Roll back

Remove only the generated instruction block and the unchanged files
you chose to install. Disconnect any project mount before removing the
trusted installation. Remove the local hook before retiring its executable.
No scheduler, agent client configuration or GitHub permission changes are
needed.

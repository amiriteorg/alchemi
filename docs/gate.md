# Gate work that agents build in parts

When several agents each build one part of a change, a defect can come from
any of them. `alchemi gate` decides on one commit and hands every new finding
to the part that introduced it. The finding keeps its ID until a repair
closes it. The command only reads local Git objects. It needs no account,
key or model and never uploads source.

## Check one part

Run this at the repository root, where `$BASE` is the commit the work
started from.

```sh
alchemi gate . --base "$BASE" --head HEAD --owner api --format json > api.json
```

The rules committed at the base apply, so a part can't loosen them. Findings
the base already has never count. Edits outside a commit are not read.

| Exit | `decision` | Meaning |
| --- | --- | --- |
| 0 | `passed` | No new findings in the files that were reviewed. |
| 1 | `failed` | At least one new finding, or a repair that was refused. |
| 2 | `broken` | Nobody can tell. A changed file could not be parsed before and still can't, or the input is wrong. Wrong input gives a message on standard error and no JSON. |

`reason` says it in one line. Each entry in `tasks` holds all its owner needs.

| Field | Use |
| --- | --- |
| `id` | Refer to the finding. It stays the same in later decisions. |
| `owner` | Who has to act. |
| `rule`, `ruleDigest`, `file`, `line` | What is wrong and where. The digest changes with the rule, the scanner or the project's own rules. |
| `evidence`, `action` | What the rule saw and what to do about it. |
| `scope`, `affected` | This file with its nearest tests, and the code that depends on it. |
| `check` | A command that fails now and has to pass after the repair. Commit first, then run it. |
| `seen` | The commit that first showed the finding. A repair is measured from there. |
| `origin` | The commit in which its owner delivered it, if that is another one. |

`coverage` counts the changed files and names those that no rule reads.
A pass covers only the reviewed ones. A new link in the place of a source fails
the gate if it leads to something that the review does not read.

## Check the integrated branch

List the commit each part delivered. The integration answers for the rest.

```sh
alchemi gate . --base "$BASE" --head integration --owner integration \
  --origin api="$API_COMMIT" --origin web="$WEB_COMMIT" --format json
```

`owners` counts the open findings of each part. One that came from `web`
keeps the ID it had there and never counts as a new integration defect, even
if the merge moved it. If a part has already repaired a finding but the
integrated branch still has it, the integration answers for it. `origin`
gives the file and line on the part's own branch.

## Check a chain of steps

For work where each step builds on the last, name the previous step with
`--since` and the earlier ones with `--origin`.

```sh
alchemi gate . --base "$BASE" --head "$STEP_3" --owner step-3 \
  --origin step-1="$STEP_1" --since step-2="$STEP_2" --format json
```

Only findings that are new since step 2 decide. `changed` lists earlier ones
that this step moved or edited, with the step that introduced them.

## Check what the parts agreed on

If a plan says which part writes which files, pass it to every run with
`--plan`. It takes JSON or the path of a file outside the project.

```json
{
  "contracts": [{ "files": ["src/db/store.ts"], "owner": "db" }],
  "parts": [
    { "id": "api", "scope": ["src/api/"], "tests": { "files": ["src/api/routes.test.ts"] } },
    { "id": "db", "scope": ["src/db/"], "tests": { "files": ["src/db/store.test.ts"] } }
  ]
}
```

An entry that ends in `/` is a folder, and any other is one file. A contract
names files that several parts rely on and the part that writes them. The
`id` of a part is its name in `--owner` and `--origin`. Other fields are
ignored. Two parts can't share a file.

| Rule | A part gets this task when |
| --- | --- |
| `parts.private-import` | it imports a file of another part that no contract names. |
| `parts.open-stub` | code that it has to write still says that it is not implemented or, if somebody else wrote it, still only fails. |
| `parts.untested-contract` | none of its tests runs a contract that it owns, or each of them replaces it. |

Name the common step that wrote the types and placeholders with `--since`, for
example `--since scaffold="$SCAFFOLD_COMMIT"`. What it left open goes to the
part that has to write it. Until that part has a commit, `waiting` counts it
and the others can pass. Whoever integrates the parts may use the files of all
of them. A placeholder in a file that no part has to write is their task, as
soon as `--origin` names every part.

Placeholders are found in JavaScript, TypeScript, Python and Rust. The other
two rules don't read Rust. All three are opt-in, because a plan is.

A part sees only the common step. If it imports a private file that another part
adds, only the integrated branch shows that. Pass that decision to the next run
of the part with `--prior`. The finding stays open until the branch no longer
names the file, although it doesn't have it.

The first rule also finds a private file behind an alias such as `@/db/client`.
What a package or a `tsconfig.json` offers under its own name is for everybody.
So is every name that the common step put into a file. A name that the part adds
there later is its own, and `private` in the task lists it.

The third rule says nothing when it can't be sure. If a test starts a program or
leads to a name that this review can't follow, such as an alias that only a
bundler knows, the contract could run in a way that no import shows.

## Check many parts at once

Every run reads the whole base. When many parts start from one commit, let one
process keep it.

```sh
alchemi serve --socket "$HOME/.alchemi/base/socket" &
alchemi gate . --base "$BASE" --head HEAD --owner api \
  --server "$HOME/.alchemi/base/socket" --format json
```

The decision is the same, byte for byte. The first run reads the base and all
others share it, also from other worktrees of the repository. Everything about
the change itself is read from Git for each run, and nothing is stored on disk.

`serve` keeps up to 1,024 MiB of bases, or `--memory-mib`, and drops the longest
unused one first. `alchemi serve --socket PATH --status` prints how much memory
they take, the highest amount so far and how often one was reused.

If the server is gone, stops answering or is another build of Alchemi, the run
decides by itself and says so on standard error after the decision. So you can
restart or update the server at any time.

The folder of the socket has to be open to you alone. `serve` creates the last
folder of the path if it is missing. Keep the socket away from the agents whose
work is checked. A Unix socket path can have about 100 characters.

## Close a finding with evidence

After a repair, pass the last decision along. Use `-` to read it from
standard input.

```sh
alchemi gate . --base "$BASE" --head HEAD --owner api --prior api.json --format json
```

Every finding is read from Git again. The earlier file only says which ones
to follow, so nobody can close a finding by editing it or by saying so. A
finding that is gone appears in `closed` with the commit where its check
failed and the commit where it passed. `stale` lists findings that this run
could not follow, for example because the rule changed since, or because the
branch of a part can't show what only the parts together do.

If the check was loosened instead, the task comes back with
`"state": "refused"` and `tampered` names what to restore.

- For any finding: changed review settings, a protected file, or code that
  moved where the review can't read it. Settings and protected files can go
  back to what the base has.
- For a finding about a test: a lost or skipped test, a removed or changed
  assertion, changed test data, scripts or test settings. A deleted test
  file has to come back with its tests.
- For a placeholder in a contract: a name that other parts rely on is gone.
- For an empty error handler: a comment in it and no other change.

A repair of other code may need new expectations in its tests. That does not
refuse it, but `weakened` lists each changed assertion for a reviewer.

## Leave decisions to a person

- `--accept ID` lets one finding through. Pass it on every later run.
- `--advisory RULE` reports a rule without failing. A new file that no test
  imports fails the gate, for example, unless `testing.no-import` is advisory.
- `--protect PATH` refuses a repair that changes this file or directory.
  Use it for acceptance tests.
- `--exclude` and `--large-snapshot` work [as in a review](../README.md#leave-out-vendored-code).

Take these from the operator, never from the author of the change. Keep the
decision file where that author can't write. Someone who can remove a
finding from it can hide how it disappeared, though not that it still exists.

## Keep a private file private

The plan ends with the run. If later changes should not import the file either,
turn the finding of `parts.private-import` into a
[local rule](../README.md#compile-a-local-rule).

```sh
alchemi rules boundary . --decision api.json --plan "$PLAN" \
  --accept "$FINDING_ID" --postmortem run-42 --install
```

Use the decision that has the finding, not the one after its repair. The rule
keeps the file to the scope of its part. If `private` in the task has `names`,
the rule keeps only those. With two or more accepted imports of one file you can
leave out `--postmortem`. Review and commit the new file in `.alchemi/rules/`.
Reviews and gates use it once it is part of the base.

## Keep credentials out of test output

A decision shows no value from the source, but a test can print one. Take the
credentials of the change out of its output before you store it or send it to
an agent.

```sh
npm test 2>&1 | alchemi redact . --base "$BASE" > test.log
```

Each value reads `[credential from src/api.ts:12]` then. The command knows the
literals that `alchemi.security.credential-literal` reports in the changed
scripts, committed or not, and 16 characters in a row of a longer one. It takes
up to 1 MiB of text. Keep nothing if it fails: it then exits with 2 and prints
no text. Python, Rust, `.env` files and values that the program encoded are
[not covered](decisions/0245-credentials-in-output.md#limits).

## What a pass does not show

The gate applies static rules. It never runs the project, so keep the
project's own tests as a second gate. `behavior` is always `unverified`.
Reports hold paths, line numbers and fixed text. Neither they nor the IDs
depend on a value in the source. Paths can still be private.

See [how a decision is made](decisions/0232-commit-gate.md),
[when a finding closes](decisions/0233-repair-evidence.md),
[what a plan adds](decisions/0237-part-rules.md),
[what a boundary rule can see](decisions/0244-boundary-rules.md),
[what a server keeps](decisions/0236-base-server.md) and
[which credentials leave a text](decisions/0245-credentials-in-output.md).

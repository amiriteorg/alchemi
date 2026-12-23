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

`coverage` counts the changed files and names those that no rule reads.
A pass covers only the reviewed ones.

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
could not follow, for example because the rule changed since.

If the check was loosened instead, the task comes back with
`"state": "refused"` and `tampered` names what to restore.

- For any finding: changed review settings, a protected file, or code that
  moved where the review can't read it.
- For a finding about a test: a lost or skipped test, a removed or changed
  assertion, changed test data, scripts or test settings. A deleted test
  file has to come back with its tests.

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

## What a pass does not show

The gate applies static rules. It never runs the project, so keep the
project's own tests as a second gate. `behavior` is always `unverified`.
Reports hold paths, line numbers and fixed text. Neither they nor the IDs
depend on a value in the source. Paths can still be private.

See [how a decision is made](decisions/0232-commit-gate.md) and
[when a finding closes](decisions/0233-repair-evidence.md).

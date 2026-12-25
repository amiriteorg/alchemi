# ADR 0233 — Close a finding only with evidence

An agent that is told about a finding can repair the code. It can also delete
the test, skip it, loosen the assertion or move the file out of reach. Each
makes the finding disappear. Only the first is a repair.

## Decision

A finding is open until its own check fails at one commit and passes at a
later one. `--prior` names the findings to follow. Read both commits again
with the current binary. Never take an outcome from the earlier decision.

Look for each open finding from the commit of the last decision, because many
small edits are easier to follow than one large one. Look again from the
commit that first showed it. Its printed check does the same. Only if neither
finds it, it is gone.

Measure the repair from the commit that first showed the finding, so a
weakened test does not become the new normal after another attempt. On
another branch of the same work, measure from the commit where its owner
introduced it. If only the parts together could show it, see
[ADR 0237](0237-part-rules.md).

Refuse to close a finding and name the file and line when

- the review's settings or a file under `--protect` changed. The base's rules
  apply either way, so this never helps, but it would loosen the next review.
  Putting back what the base has is no such change, since the operator chose
  the base. A protected file that only the change added has to stay, because
  another step can rely on it.
- its file moved to a path that the review does not read or no longer parses.
  Only here a rename heuristic is enough, since it can only refuse.
- it concerns a test, and a changed test file lost a test, an assertion or
  its unconditional run, or test data, scripts or test settings changed.
- it reports a deleted test file, and the restored file lacks its tests.

Compare tests by their cases and assertions. Moving, renaming, reformatting
or adding tests is fine. The assertion that holds the finding may change.

A repair of other code can require a new expectation, for example when an
error is no longer swallowed. Refusing that would leave an agent no way
forward. The finding's own check is the static rule, and it did pass. Close
the finding and list the changed assertions under `weakened` instead.

If the current rules don't report an earlier finding at its own commit, it is
stale when its rule digest changed or the operator now excludes its file.
Otherwise the earlier decision is wrong and the gate breaks.

Titles, assertions and settings are compared in memory. Reports hold file
names, lines, plain script names and fixed text.

## Limits

An assertion can be weakened without losing its text, for example in a helper
that no test file contains. Swift tests are not compared, so changing one
refuses a repair of a test. A legitimate change to a test can be refused too.
Then a person decides with `--accept`.

If somebody adds equal code to the same function after the gate reported a
finding, the check of the first one passes only when both are repaired. The
gate itself can tell them apart and names the last commit that showed both.

The earlier decision has to come from a store that the author of the change
can't write. An entry that was removed from it is not followed.

## Verification

Run the ADR 0232 suites and the adapter `cases` tests. For a change to these
rules, disable the changed condition and confirm that a test fails.

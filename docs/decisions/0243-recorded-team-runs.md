# ADR 0243 — Replay recorded team runs

The rules of [ADR 0237](0237-part-rules.md) are about defects between the parts
of one change. The other Arena corpora hold single files. They can't show
whether a rule finds its defect at the right step, names the part that has to
repair it and stays quiet about code that a team really delivered.

## Decision

Keep two recorded team runs in `fixtures/arena/parts` and replay them with
`alchemi arena run --parts`. Coding agents built them from a written task, with
the prompts of a team workflow: a scaffold, three or four parts and a step that
joined them. [The Arena document](../arena.md#rules-for-agent-teams) says how.

Each step is one text file with the sources and settings that it changed, each
below a line with its path. Arena puts the steps together and asks the code of
the gate about every part and about the whole. It passes the plan and the listed
commits as the workflow would. It needs no repository and runs none of the
recorded code.

Ask twice. As delivered, no rule of the plan may report anything. Then files with
a planted defect replace the delivered ones, and Arena asks again about every
step that they change.

A label names the run, the step, the part that has to answer, the file and the
line. It comes from the place of the planted code and was written before the
first replay. If a result differs, look at the rule first. A change to a label or
a file changes the corpus ID.

Score only the rules that need a plan. If a file of a step can't be read, stop
without a score, because silence would prove nothing. Count each delivered line
once, although several gate runs read it.

## Alternatives

Small projects written by hand would have the shapes that the rules were written
for. Running a team anew for each measurement needs models and time, and gives
other code each time. A Git bundle would be shorter to replay, but nobody can
read or compare it in a review.

## Limits

These are two small projects by one model. The agents left no defect of these
kinds behind, so all six are planted. The rules were corrected with this corpus,
so a perfect score is no measurement on new code. The table of projects that
were new to the rules is, and it has to be repeated with other projects after a
rule changes in what it reports.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test arena --test plan` and
`node --test tools/arena.test.mjs`. The CLI tests pin the corpus ID and every
location. They also rebuild both runs as Git repositories and ask the real
`alchemi gate`, which has to give the same answers. The Node tests count the
lines and labels again and compare both public tables with the raw numbers.

Refresh the reference as in [ADR 0211](0211-independent-arena.md). To roll back,
revert the option, the fixtures and the report together. No other command uses
them.

## Local measurement

The first replay found seven of ten labels with no extra report. After two
corrections in ADR 0237 it finds all ten.

The first version of a pass took 774 ms on an Apple M5 Pro. For each placeholder
in a class, the gate read every file that uses it again. With each file read
once, the same pass took 213 ms. Steps that no defect changes are asked only once
since. That leaves 15 questions about 17 commits and about 140 ms.

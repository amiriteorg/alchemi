# ADR 0231 — Recognize a finding across edits

A review counted findings per file and rule. A change that fixed one empty
catch block and added another in the same file kept the count, so the new
one never appeared. The [roadmap](../../ROADMAP.md) asks for stable sites
instead, and a pipeline that hands findings to agents depends on them.

## Decision

Compare sites, not counts. Two findings of one rule with the same evidence
are the same finding if two of these three agree:

1. The line survived the edit. Match lines within a file like a patience
   diff, ignoring indentation.
2. The enclosing declarations kept their names, including test titles.
3. The statement kept its tokens. Ignore formatting and comments.

One alone is not enough. Moving code changes its line, renaming a function
changes its scope and a partial fix changes its statement. A new defect
that replaces an old one shares at most one of them.

Use each earlier finding once. A second copy of a defect is a new finding.
A repeated statement can survive as a line in the wrong function, so names
come before lines and lines only tell equal statements apart.
Look in the same file first. Follow a finding to another file only if it
has a named declaration, or if its old file is gone.

- Findings in unchanged files keep their position and need no parsing.
- Rules about a whole file, such as a missing test import, compare the
  file. An exact rename keeps them.
- A rule that already names its site in the evidence decides for itself.
  [ADR 0170](0170-rust-measurement-fallbacks.md),
  [ADR 0180](0180-unchecked-snapshots.md) and
  [ADR 0206](0206-rust-early-success.md) bind theirs to the test.
- An oversized module or function stays one finding whatever it measures.
  Report it again when it grew.

Both sides use the same base policy and the same binary, so a change to
the rules cannot look like a change to the code. The JSON report keeps its
version and fields. Only the numbers for replaced and moved findings change.

Names, titles and statements are hashed for comparison in memory and never
leave the process. An exported fingerprint may use only the `shape` of a
line, which holds declared names and syntax. It replaces every literal with
its syntax kind and drops comments, so nobody can use it to test a guess
for a password in the source.

## Bounds

A large change can move thousands of files, and one statement can span
thousands of lines. So look a finding up by what has to agree instead of
comparing every pair, and read each statement once however many lines
start in it. One comparison has five million steps for its statements and
declarations, and twenty more for each byte that it reads. Real code needs
less than one step for a byte. When none are left, the remaining lines can
only match by their place.

## Limits

Two identical statements in the same function are told apart by their lines
only. A finding that moves to another line, function and wording at once is
reported as new. A file that no longer parses offers no names or statements,
so only surviving lines and positions can match.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test identity --test review
--test rules --test index`, the adapter `sites` tests, the CLI `change::`
unit tests, `make check-review check-ci check-github-review check-github-org`
with the fixture images and the full profile. Revert this change to restore
counting. There is no stored state to migrate.

## Local measurement

The first version compared every pair and read a block again for each line
with two statements in it. On an Apple M5 Pro a change that moved 9,000
files took 16 seconds and takes 3 now. A file with 4,000 lines of two
statements each took 41 seconds and takes less than one now. Both versions
described 1,341,607 lines of 9,288 real files in the same way and gave the
same reports for 3,092 reviews and gate runs of real commits.

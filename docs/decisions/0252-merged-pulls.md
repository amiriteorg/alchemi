# ADR 0252 — Replay merged pull requests

Code that was written for a benchmark can't show how often a review interrupts
somebody for nothing. The pull requests that a project merged can. Somebody
looked at each of them and took it.

## Decision

Keep every finding in the merged pull requests of two projects, with a reason,
in `docs/benchmarks/merged-pulls.json`. `tools/arena-pulls.mjs` replays them:

```sh
ALCHEMI_BIN=target/release/alchemi node tools/arena-pulls.mjs \
  docs/benchmarks/merged-pulls.json amiriteorg/alchemi=PATH amiriteorg/invincible=PATH
```

Each path is a full clone. The tool follows the first parent of each commit. A
merge has the proposed commit as its second parent, and a squash is that commit.
The review is the one that CI runs, with the merge base, the rules of the base
and the exclusions that the file lists. The tool runs none of the reviewed code.

A reason is one word, such as `gap` or `moved`. The file explains each word once
and counts it as worth it, meant or wrong. That way the numbers show which cause
is common, and so what to change in a rule.

A replay matches findings by pull request, rule, file and line and keeps the
reasons that it knows. It exits 1 and lists the findings that have none. A
finding that the rules no longer make stays in the file as `gone`. A test fails
if one of these was worth acting on, so a quieter rule can't hide what it lost.

CI doesn't replay. It needs both histories and takes several minutes. It checks
that each finding has a reason and that the public tables match the file.

## Alternatives

Asking the authors what they think of each finding would be better evidence than
one reader. In at least 304 pull requests the author worked with a coding agent
whose session is over.

The comments of other reviewers and later fixes could show what this review
missed. That is a second study, with labels of its own.

## Limits

One reader gave all of the labels: the coding agent that also works on the
rules. Both projects have the same owner. The authors could run other checks
first, in later pull requests of `alchemi` also an earlier version of this
review. So the file shows what is left when a change is merged, not what a
review finds while somebody writes it. It can't show misses.

## Verification and rollback

Run `make check-arena`. The tests build a repository with a merge, a squash, a
skipped branch and a direct commit, and replay it with the real program. To roll
back, revert the tool, the file and its section in the Arena document together.

## Local measurement

The rules of commit `66f76c2` read 524 pull requests with 224,352 added lines.
442 of them had no finding. Of the 201 findings, 45 were worth acting on, 149
were meant and 7 were wrong: five error messages and two rows of dots, reported
as credentials. Most of the meant ones have one of three causes. A test runs or
reads the file but doesn't import it (39), a comment in an empty handler gives
the reason (39), or a file moved with everything in it (26).

# ADR 0251 — Leave vendored code out of a CI review

[ADR 0230](0230-operator-scope.md) lets an operator leave vendored code out of
`alchemi review`, but not out of `alchemi ci`. The repository of the Invincible
Wrangler tracks 24,938 source files of other projects. Each CI review of it
stopped at the limit of 20,000 files, and so did the command that an agent runs
before a pull request.

## Decision

`alchemi ci` takes `--exclude` and `--large-snapshot` for every static review.
That includes `--nightly`, which used to reject the larger limit.
`alchemi inventory` already takes both, and `alchemi-flow start` needs the same
inventory from CI. Both are still refused with `--spec`. `--exclude` is also
refused with the source growth limits, which count every committed source.

A clean verdict covers only what somebody read, so every result names the rest.
`review.json` and the properties in `review.sarif` list each exclusion, and
`digest.md` names the first ten. If two commits are compared, the new field
`changed` counts the supported files behind an exclusion that differ between
them. A renamed file counts twice. `alchemi review` and `alchemi gate` report
the same number.

The Action has the input `exclude`, with one repository path per line. It
accepts this for static pull request reviews only. A scheduled inventory can
upload its findings, and leaving code out there would close alerts that nobody
looked at. The Action rejects a report whose exclusions differ from the ones it
asked for. Its comment on the pull request names them.

`alchemi-flow onboard`, `start` and `pre-pr` take the same flags, so an agent
checks what CI checks. Onboarding writes them into the instructions, the
optional hook and the optional workflow. The instructions ask the agent to name
every change to an excluded path. Paths may only have plain characters there,
because an agent copies them into a shell.

## Who decides

An exclusion can hide a change. It still never comes from a file that Alchemi
reads in the reviewed repository. In CI, the command line is part of the
workflow file, and GitHub runs a `pull_request` workflow the way the pull
request defines it. Such a pull request could already pause the review or remove
it. Protect the file against all of this at once, with a code owner for
`.github/` or a workflow that the organization requires.

The flags in `AGENTS.md` only decide what an agent checks on its own. They
change nothing in CI.

## Limits

- Nobody reads an excluded change. `changed` says how many files it has, not
  what they do.
- Only supported sources count, as in the rest of the review. A change to an
  excluded binary or text file is in no number.
- Every exclusion must match a supported file in one of the two commits. Once
  the last one is gone from the target branch, later reviews fail until somebody
  removes the path from the workflow.
- An older Action ignores the input. It reads everything and may stop at a
  limit.

## Verification and rollback

Run the CLI review, gate and serve tests, `make check-ci check-github-review`
and the full profile. Review a repository with more than 20,000 tracked sources.
To go back, remove the input and the flags. Reports without exclusions are the
same as before.

## Local measurement

On an Apple M5 Pro with 18 cores, a review of 23 changed sources in the
repository named above took 5.5 seconds and 364 MB. The inventory of the 9,589
files outside the exclusions took 4.9 seconds. Both exit 2 without the flags.

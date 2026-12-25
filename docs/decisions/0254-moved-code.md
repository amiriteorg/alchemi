# ADR 0254 — What moved is not gone

A review reports a public name that a changed file no longer has, and a test
file that was deleted. In the [merged pull requests](0252-merged-pulls.md) 26 of
33 such findings were about a file that had only moved. A module that was split
into several files got a finding for each of its names, even if it still handed
all of them on with `export *`.

## Decision

A name is gone only if an import of its old path no longer finds it. The review
starts at the file, or at what an import of that path leads to now: the end of a
link, `cart/index.ts` for `cart.ts`, another ending or a package. From there it
follows each `export *` and `from … import *`.

If nothing took the place of a deleted file, its names can have moved with it. A
file that the change added or edited has taken a name over if that name is new
there and most of the old file's lines are there too. A name alone proves
nothing, since many files export `default` or `main`. Comments and imports don't
count as lines: many files share a license or the same imports, and a relative
import changes with its folder.

A deleted test file is a finding unless each of its tests has a new place with
the same titles and the same assertions. The runner has to take that place as
well: `cart.ts` doesn't replace `cart.test.ts`. A test that runs can't become a
skipped one. A helper without any test has to move unchanged.

In doubt the review reports, because a change must not be able to hide what it
took away. That holds for a name that only a star from another package, a file
that doesn't parse or a running program could offer.

## Bounds

Somebody can move thousands of files at once. A deleted file is compared with at
most 20 places for each of its names and for each ending of its path, the
longest ending first. One review compares up to 50 million names and lines,
keeps 200,000 tests and follows a star through 1,000 files. It reports what it
didn't get to.

## Alternatives

Git finds a renamed file by its similarity. It pairs each deleted file with one
new one, so it misses a split module and a file that another one took in. It
also can't say which names were left behind.

A name that is new somewhere else could count as moved without looking at the
rest. Then a deleted page would hide behind any new page, since all of them
export `default`.

## Limits

These are reported although nothing is lost: names that `__getattr__` serves, a
module that was rewritten while it moved, the smaller part of a deleted module
that was split without an index, and a helper in a test folder whose imports
changed with its place. The settings of a test runner are not read, so a project
with test names of its own can get a finding for a moved test.

## Verification and rollback

Run the adapter `offers` and `cases` tests, the CLI `moved` unit tests and the
CLI names, review and gate tests. After a change to one of the rules, replay the
merged pull requests and compare the findings for the histories of some public
projects before and after. To roll back, revert the three modules together with
their two calls in the comparison.

## Local measurement

**Merged pull requests.** 26 of the 33 findings are gone: 25 names and the test
file. The seven that are left are names that no other file needed any more.

**Public histories.** We reviewed 4,143 commits of 23 JavaScript, TypeScript and
Python projects, all that change or delete such a file in the part of the
history that we had. 151 of them can't be reviewed, before and after.

| | Before | Now |
| --- | ---: | ---: |
| Findings for a name that is gone | 3855 | 1260 |
| Commits with such a finding | 202 | 174 |

Nothing new came in. Did a finding go away that should have stayed? A script
that only uses Git and a regular expression looked for each of the 2,460 places
that no longer have one:

- 2,134 names are new in another file that the commit changed, and 11 are still
  where they were.
- 315 are default exports without a name. Git calls 297 of them renamed. We
  looked at the other 18, and each has a successor.

Of the 1,260 that are left, 1,070 names came up nowhere else. The other 190 did,
mostly in code that was rewritten on its way.

45 commits delete a test. They had 482 findings for lost test files and now have
367.

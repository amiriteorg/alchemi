# ADR 0255 — A name that nobody can miss

After [code that moved](0254-moved-code.md) no longer counted as gone, the
[merged pull requests](0252-merged-pulls.md) still had seven findings for a
removed name. All seven were helpers that the project had stopped using. In a
younger project such findings were the only reason why two pull requests failed.

## Decision

A name that is gone is no finding if nobody can miss it. All three of these have
to hold, and the first two are read from the base, so a change can't arrange
them for itself.

**Nobody else can have it.** For a script, at least one `package.json` lies
above the file, and each of them says `"private": true` and has no `files`,
`keywords` or `publishConfig`. For Python, no `setup.py` lies above the file and
no `pyproject.toml` with `[project]`, `[build-system]` or `[tool.poetry]`. A
manifest that is excluded, linked or broken counts as one for others.

**The project has used it.** Its own module does more with the name than declare
it, or another file that leads to the module loads and uses it. That file can't
be a test. A name that waits for a framework, a person or another program looks
like one that nobody uses, so the review still reports it. The same goes for a
declaration with a decorator. A file that only imports a name or hands it on
doesn't use it.

**Nobody has it now.** Git searches every file of the new version, also those
that a review doesn't read: a page, a workflow, a notebook, a file that somebody
excluded. Only Markdown, reStructuredText, AsciiDoc and text files don't count.
For a script, the word in any other file is enough to report the name, even in a
comment. In Python the word can easily be something else. `ring` is also a class
in a style sheet. So the file has to lead to the module as well: through
imports, or because it names the module, or another one that can hand the name
on.

A review with a contract doesn't read every manifest and reports each name as
before. So does a comparison without a repository, as in the Arena.

## Bounds

A review searches for up to 200 names and then for up to 200 Python modules,
none longer than 200 characters. It reads up to 1,000 files to see who has used
a name and searches up to 500 MB for modules that hand one on. Whatever is over
a limit is reported as before. So is everything if Git can't read a file, for
example in a partial clone.

## Alternatives

`"private": true` alone would be simpler. Many projects have it in their root
and publish the packages below it, and some publish a package whose own manifest
says it, because a build writes another one. `files`, `keywords` and
`publishConfig` give most of those away.

We could look for users in the endings that can have some, such as `.vue`. Such
a list is never complete, and a missing ending would hide a broken page. The
list of endings that only have prose can be too short without any harm.

A name without a user anywhere could count as unused without the second
condition. That would hide each entry point that only a framework calls.

## Limits

These are reported although nobody misses them: a default export, a name that is
a common word, and one whose only users are files that the review can't read as
code, such as `.svelte`.

These are not reported although somebody can miss them:

- a name that another repository takes from a private one by its path
- one that a program puts together while it runs
- one that is only used in a submodule, in a Markdown page with code, or in a
  file that Git ignores or a sparse checkout left out
- one that a Python file gets from an object, if that object came through a
  module that the import graph can't follow

Nobody is told any more that an unused helper of a private project is gone. That
helper can be a check whose last call the same change took away. Whoever reads
the change sees both, but this rule only asks if something is broken now.

## Verification and rollback

Run the adapter `uses` tests, the graph `build` tests, the CLI `unused` unit
tests and the CLI unused, names, review, gate and serve tests. After a change to
one of the conditions, replay the merged pull requests, compare the findings for
the histories of some public projects and look for every name that went quiet
with Git alone. To roll back, remove the call of `unused::drop`.

## Local measurement

**Merged pull requests.** Five of the seven findings are gone, and nothing else
changed. One that is left is about a constant that moved into another file,
which keeps it to itself. The other is about a list that only a test had used.
Of the 524 pull requests, 469 have no finding now. In the younger project both
of the failed ones pass.

**Applications.** The rule was done when we picked eight applications to try it
on: bedrock, CTFd, documenso, healthchecks, hoppscotch, outline, plane and
stable-diffusion-webui. We reviewed 1,913 commits that change or delete one of
their modules.

| | Before | Now |
| --- | ---: | ---: |
| Findings for a name that is gone | 741 | 540 |
| Commits with such a finding | 103 | 82 |

Nothing new came in. Did a finding go away that should have stayed? A script
that only uses Git and words looked for each of the 200 names in the new
version. 193 come up nowhere. We looked at the other seven. One is only in
prose, four are a common word in a text about something else, and two are lists
of exports whose names are all gone. None of the 200 was still needed.

Then we made the rule stricter in two places. An import alone no longer counts
as a use, and a Python file can now also get a name through a package that the
import graph can't follow. The results for these commits stayed the same.

**Public histories.** In the 4,143 commits of [ADR 0254](0254-moved-code.md), 33
of the 1,260 findings are gone. All of them were in private packages and
examples of three projects. The others have packages that somebody can install,
or a file that still has the word.

**Time.** Git has to read every file, so a large project pays the most. A
TypeScript project with 19,000 files and 74 MB lost 200 names at once, and its
review took 3.4 seconds instead of 2.9. Four Python projects with up to 18,000
files and 65 MB took between 1.1 seconds less and 0.4 seconds more. A review
that doesn't miss a name does none of this.

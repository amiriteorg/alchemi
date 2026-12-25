# ADR 0241 — Follow links to sources

Git can hold a symbolic link in the place of a file. One link with the name of
a source used to stop the whole review with exit 2. TanStack Query has 43 of
them, because each package links to two shared settings files. An operator had
to exclude every link by hand, and the next one stopped later reviews again.

## Decision

Follow links inside the project in a static review. Review a file once, in its
own place, and let an import of a link lead to the file where the link ends.
This holds for JavaScript, TypeScript, Python and Rust. A linked
`package.json` or `tsconfig.json` counts with the text of its target. A file
that turns into a link to another reviewed file keeps its exports and tests.

A changed link is a changed input like any other, and links are part of the
snapshot ID. A project without links keeps the ID it had.

Report a link that leads to something the review did not read as
`syntax.link`. It names the target, or says that it leads to no file in the
project. Otherwise an author could move code behind a link and get a clean
review of it. Only a new link of this kind is a finding of the change. An
inventory lists all of them. Say nothing about a target that the operator
excluded, because the report already names it, or about a link with the name of
a settings file. An import of such a link is neither missing nor unresolved.

`alchemi gate` counts a changed link to something unread as skipped. It refuses
to close a finding whose file became one.

Read what a link names from Git or from the link itself. Never open the path
behind it. Give up after 40 links in a row, as systems do, and on absolute
targets.

A submodule with the name of a source, such as `vendor/three.js`, is a folder.
It no longer stops a review.

## Alternatives

Listing changed links in the report would need no new rule, but the review of a
change that hides code would still pass. Reading a link as a copy of its target
would repeat every finding there and call the copy untested.

## Limits

A link to a folder is not followed, so a new import through it can still look
unresolved. Anything that runs project code, `trace-tests` and test plans still
need regular files and stop at a linked source. They could not say what is
missing. `alchemi scan` and `alchemi audit` skip links as before. A gate treats
a contract or a test that became a link as removed. A system that checks out
links as text files shows that text in a review of working changes.

## Verification and rollback

Run the CLI review, gate, plan and rules tests and the graph tests. Compare a
working change with the same change after a commit. Test chains and circles of
links, targets outside the project, a link that replaces a file and the other
way around, an ignored link and an excluded target. Reports have no new field.
An older version stops at the first linked source, as it always did.

## Local measurement

The earlier version refused all four comparisons of TanStack Query at
`40991b1632` with commits 1, 5, 30 and 120 behind it. This one reviews each in
less than a second and finds every link readable.

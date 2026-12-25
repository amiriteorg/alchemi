# ADR 0230 — Let an operator leave vendored code out

A repository can carry other projects' source. One TypeScript application
tracks 29,498 of its 41,487 files that way, plus a 2.4 MiB generated schema.
Every review stopped at a size limit, so none of its own code was reviewed.

## Decision

`alchemi review` and `alchemi inventory` accept `--exclude <path>`, one file
or directory per flag, relative to the repository root. They also accept the
`--large-snapshot` limit of ADR 0220. The `ci` command was left unchanged
here. [ADR 0251](0251-ci-scope.md) adds both flags to it.

An exclusion is a trust decision, so only the command line can make one.
Never read it from the reviewed repository, whose author could use it to
hide a change. Each exclusion must match a supported file on either side.
Otherwise the command exits 2, since a typo would look like a wider review
than the one that ran. The report lists every exclusion with the number of
supported files it left unread. A clean verdict covers only the rest.

An import into an excluded path is not a missing module when the file
exists. An import with no file behind it is still reported.

Reject both flags with `--spec`, because an executed contract needs the
whole project. Reject exclusions with `inventory --target`, whose growth
measurements cover every committed source.

One unreadable file used to end a scan before the next was read. A scan now
names up to 20 unreadable files at once, and an incomplete inventory names
them too. Both still exit 2 without findings on stdout.

## Verification

Run the CLI scan, review and rules suites, `make check-review check-mcp` and
the full profile.

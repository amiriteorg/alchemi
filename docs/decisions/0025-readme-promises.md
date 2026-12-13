# 0025. Require examples for listed features

Accepted

## Context

The [pricing fixture](../../fixtures/documented-pricing/promises.md) shows
working calls for nine and eleven seats. Its final bullet promises a discount
at ten seats. The project tests and both calls pass even though the discount
starts one seat late. An examples-only audit cannot account for this omission.

## Decision

Use an explicit `--promises` flag. The default document is the audited
project's README.md. An explicit `--examples FILE` selects a different document.
Use a separately reviewed file for independent acceptance. The mode works
with audit, repair, challenge, strengthen and compare. Compare still requires
a JSON contract and defaults to the reference README for both projects. It
rejects missing and unsupported examples before comparing outputs.

The adapter scans the bounded document in source order using the
[existing fence parser](0013-documented-examples.md). Its supported Markdown
subset has these rules.

- A heading starts with one to six hashes and whitespace. The supported names
  are Features, Core features, Requirements, Functional requirements, User
  stories and Acceptance criteria. Matching ignores case, a trailing colon
  and closing hashes. Deeper headings stay in scope until a heading of equal
  or lower depth ends the section. Fenced text never defines a section.
- A single-line list item begins with `-`, `+`, `*` or digits followed by
  `.` or `)` and whitespace. Optional task markers have no effect on status.
  Empty titles and documents without recognized promises are errors.
- Indent the opening fence to at least the list content column, using spaces.
  Only blank lines may separate the bullet from the fence. One such block can
  supply multiple cases. Every other selected block remains a standalone
  requirement, including additional blocks and examples outside the section.
- Never evaluate snippets. Apply the existing limits of 100 total requirements,
  32 execution slots and one runtime. An unsupported selected block stays
  unverified. A bare promise has no cases. A matching title elsewhere supplies
  no evidence. ID collisions are errors.

## Evidence and compatibility

Version 1 keeps the original examples-only outputs. With the new flag,
`examples.entries` gains an optional `promiseLine`. Its presence associates
`PROMISE-L<n>` with the bullet at that line. The existing `line` locates the
opening fence, or equals `promiseLine` when no fence was attached.
`exampleLines` lists the calls. An unsupported block records `unsupportedLine`
and has no calls. Standalone blocks keep their existing `DOC-L<n>` identity.
The document bytes and mode participate in the snapshot. Changes require
a fresh audit before reusing a repair or challenge.

The coverage strip counts promises with parseable examples separately from
promises that passed. This measures the supplied cases. A reviewer still
needs to check whether the examples express the intended behavior. Lists
outside the supported grammar and arbitrary prose receive no assessment.

CLI reports include bullet titles. Treat reports as private and drafts as
answer keys. The MCP operator must provide `--audit-spec`, `--audit-examples`
and `--audit-promises` at startup to enable this mode. The server checks
source order, identities, missing cases and statuses, and strips titles.
No new client arguments, persisted data or dependencies are required.
Upgrade the CLI and server together. Omit the new flags to restore prior scope.

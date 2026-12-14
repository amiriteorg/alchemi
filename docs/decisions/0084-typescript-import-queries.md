# ADR 0084 — TypeScript import queries in generic calls

## Context

The pinned TypeScript grammar can reject a valid call such as
`load<typeof import("./store")>()`. With a value argument it can also
return a clean tree containing two comparisons. This hides focused tests,
loses call edges and gives the mutation sampler two bogus targets.

## Decision

For TS, TSX, MTS and CTS, inspect the first tree even when it has no
syntax errors. Restrict recovery to a less-than expression whose right
operand is a complete `typeof` query on an import of one string literal,
optionally followed by plain dotted properties. Require a closing angle
bracket and an opening parenthesis after the operand, allowing whitespace.

In a private parser input, change the last letter of each matched import
keyword to uppercase. This gives the grammar a same-length identifier.
Require every affected query to occur at its original byte offset inside
the type arguments of a call. Keep these substitutions for a subsequent
typed template retry. Require a clean final parse. Source consumers and
the project compiler always receive the original text. Preserve module
links and exclude the substitute identifier from indexed calls. Follow
the actual callee when the grammar attaches await to a typed function.

This is syntax recovery only. More complex type arguments and comments
within the argument list remain subject to the grammar's limitations.
Use the TypeScript compiler to verify types. A link alone cannot establish
that an imported module executed.

## Compatibility and checks

Tag cached TypeScript digests so an existing index rebuilds these entries
once. Keep public snapshot IDs content-based. Older versions will see a
digest mismatch and reparse the entries on rollback. No CLI schema changes.

Test empty and nonempty calls, typed templates in the same file, awaited
route handlers, ordinary comparisons, malformed inputs and cache refresh.
Run the suites in AGENTS.md including the trusted TypeScript fixture.

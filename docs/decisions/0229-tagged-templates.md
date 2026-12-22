# ADR 0229 — Read tagged templates with row types and raw text

Two valid forms of tagged template left whole files unread. The pinned
TypeScript grammar loses its place in ``yield* sql<{ id: string }>`...` ``,
the usual way to write an Effect SQL query. All three script grammars also
reject ``String.raw`C:\repo\x.ts` ``, although only an untagged template must
hold valid escapes. In one large TypeScript project these forms and others
raised raw parser errors in 205 files.

## Decision

Extend the typed-template retry of ADR 0084 and 0224. The invented token may
wrap a `yield`, an `await` or a conditional that ends in the tag. A method
call on the template can instead turn everything before it into one error
node. Accept that only when the node holds a single expression ending in
complete type arguments and a backtick follows directly. Blank the types as
before and require a clean parse.

Only after an ordinary parse fails, retry a private copy in which the
backslash of each invalid `\x` or `\u` escape becomes an underscore. Then
require every changed byte to land in the literal text of a tagged template
or in a comment. A changed byte in a string, an untagged template or a
substitution rejects the file with its original error.

Keep byte offsets, line endings, snapshot IDs and the project source
unchanged. Version the index facts for every script extension.

Fourteen of the 205 files stay unread. They use variance annotations, member
types on `import()` and other separate grammar gaps. A new grammar release
would be the better fix for those.

## Verification

Run the CLI scan, policy, index and review suites, the adapter tests,
`make check-typescript check-mcp` and the full profile.

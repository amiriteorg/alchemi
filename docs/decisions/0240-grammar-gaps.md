# ADR 0240 — Read more valid JavaScript and TypeScript

The pinned grammars are the newest releases, and both reject valid code.
A review has no findings and no imports for a file that it can't read, so it
stays incomplete. That was the case for 2,794 of 102,174 script files. Every
review of the Invincible Wrangler was incomplete because of 14 of them. Other
code was misread. `f<import('./a')>(b)` became two comparisons.

[ADR 0084](0084-typescript-import-queries.md), [ADR 0224](0224-tsx-text.md) and
[ADR 0229](0229-tagged-templates.md) each added one form with a retry of its
own. A file with two of these forms could still fail.

## Decision

Replace the three retries by one module. It closes every gap in a private copy
of the same length, parses the copy and goes on until it finds no more:

- `import('./a').B` in any type
- words such as `abstract`, `using` or `in` as the name of something, and
  reserved words where only a name can stand, as in `<label for="a">`
- `R&D` in the text and `?a=1&b=2` in an attribute of an element
- `({ a: b }: C) => D` as a type
- escapes in a template that is a type, `\x` in raw text and a NUL in a string
- the types of a tag, as in ``sql<Row>`...` ``
- `export type *`, `in` and `out` before a type parameter, `keyof readonly A[]`,
  `global` in a module, `accessor` and `assert { type: 'json' }`
- members that only a line break separates

The text or the place of an error gives these away. A wrong guess costs
nothing, because the new tree has to show that the changed text is what it was
taken for. Otherwise the place gets its text back. Only a tree without any
error counts, so wrong code next to a gap stays an error. A file that the
grammar reads alone stays readable.

Every position and every name still comes from the source. An import in a type
is a link and never a call.

A file gets at most 32 rounds and 16 MiB of parsed text, and all of its rounds
share the time of [ADR 0239](0239-one-file.md). The proof goes down from the
root to each gap, so its number of steps has a limit as well.

## Alternatives

A fork of the grammars would fix the cause, but we would have to review its
generated parser and merge every release. Parsers such as oxc and swc read all
of this. All rules, the rule compiler and the identity of findings use
Tree-sitter nodes, so a change of parser is a project of its own.

## Limits

These stay unread: Flow, `export default function (): A;` without a body,
`import defer`, `with` after an export, `for (using a of b)`, `await` as a
name, `type as = A`, `export { type as a }`, `({ a: b }) => C` as a type
without one for its parameter, and a generator after `a = () => {}` without a
semicolon. So does a class in a script with more than about 30 generators
that each follow a field without a semicolon, and so do more than about 11,000
imports that are each a type argument of the one before. An import among the
types of a tag gives no link.

The grammars also accept some wrong code, as they did before. The compiler of
the project remains the check for that.

## Verification and rollback

Run the adapter tests, the CLI scan, policy, index and review suites,
`make check-typescript check-mcp` and the full profile. For a change to this
module, compare random programs with the TypeScript compiler too. Unit tests
missed files that such a comparison found.

Index rows for TypeScript files get a new tag. An older version reads these
files again after a rollback.

## Local measurement

| Files | Read before | Read now |
| --- | ---: | ---: |
| Alchemy and Effect sources, 24,054 | 23,778 | 24,053 |
| Hono, Zod, tRPC, TanStack Query and the Wrangler, 13,743 | 13,711 | 13,743 |
| Types and modules in installed packages, 26,403 | 24,521 | 26,322 |
| Scripts in installed packages, 37,974 | 37,370 | 37,411 |

No file was lost. Seven of the unread type files are invalid, and nearly all
unread scripts are Flow. The TypeScript compiler builds the same tree for 2,125
of the 2,149 files that are new. For files that the grammar read before, the
same is true of 5,847 out of 5,994. The rest differ in the order of operators.
Alchemi and the compiler lead 98,105 of 98,115 relative imports to the same
file.

In 96,000 random programs no valid one was lost. Of the 92,779 valid ones, 219
stay unread.

Reading takes 6 percent longer for the Alchemy and Effect sources, 7 percent
for scripts and 31 percent for type files, of which 1,801 more are read. The
Wrangler takes as long as before.

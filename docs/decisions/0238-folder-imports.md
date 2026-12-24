# ADR 0238 — Follow an import of a folder

A review read `import { total } from './index'` and skipped `from '.'` and
`from '..'`. Both name the index of a folder. TanStack Query has 205 of them
and Hono 64. Every module behind such an import looked untested, a deleted
index went unnoticed, and a test was not listed as affected. `from '../'` was
read, but a file with the name of the folder came first.

## Decision

Treat `.` and `..` as paths in a review. A name such as `.hidden` stays a
package. The index already kept these names, so no cached row changes.

A path that ends in `.`, `..` or `/` names a folder and never the file next to
it. Look for its index only. An index in the project root counts too.

Node reads the manifest of a folder before its index. Do the same with the
`main` field of a `package.json` below that folder. Follow it through a simple
TypeScript build like any other path. Try the index if it leads nowhere. Skip a
`main` that is empty, absolute or outside its folder.

A build often writes the file that `main` names, so nobody can tell that a new
import of this folder is wrong. Don't report it as unresolved. Still report a
lost module when the same `main` led to a file in the base. A changed `main`
that leads to no source file is not a lost module.

## Limits

`exports`, `types` and `module` are not read here. Node ignores the first for a
path, and the other two only matter to other tools. An audit without a pinned
workspace reads the index of a folder, not its manifest.

## Verification and rollback

Run the suites of [ADR 0055](0055-build-links.md), the graph tests and the CLI
index, trace, inspect and review tests. Test a file with the name of a folder,
the project root, a path above it, malformed manifests, an entry file that a
build writes and an index that a change deletes. No report or cached row
changes its format, so an older version can read them all.

## Local measurement

The TypeScript compiler resolved 41,682 relative imports in five projects:
Hono, Zod, tRPC, TanStack Query and Invincible Wrangler. Alchemi led 41,677 to
the same file. In the other five, both `entrypoints.js` and `entrypoints.ts`
exist. The compiler picks the second and a running program the first.

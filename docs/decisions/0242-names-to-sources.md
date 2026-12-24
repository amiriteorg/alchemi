# ADR 0242 — Follow a name to its source

Projects often import their own code by name, such as `@shop/price` or
`@/lib/price`. A manifest, `pnpm-workspace.yaml` or a `tsconfig.json` says
which file that is. A review only followed plain `exports` of packages that
the root `package.json` lists, and none of the 19,008 imports of this kind in
five large projects. Modules behind them looked untested, a change to one
listed no tests, and nobody noticed a deleted one.

## Decision

Follow each name that the project itself explains, in the order of TypeScript
and Node. Read the files that explain it as data. Nothing that is installed
counts, and no registry, compiler or script is asked.

**Settings come first.** Use the `tsconfig.json` or `jsconfig.json` nearest to
a file, or the project among its `references` that has the file, as an editor
does. Follow `extends` as long as it is a path. Of the patterns in `paths` the
one with the longest text before its star counts, and nothing but its targets.
A name without a pattern can lead to a path below `baseUrl`.

**Then packages.** A name with `#` is in the `imports` of the nearest manifest.
A package can use its own `exports` by name. For any other name a manifest
around the file has to take the package from the project, with `workspace:`,
`link:`, `file:` or `portal:`. Packages of a workspace are those that
`workspaces` or `pnpm-workspace.yaml` list, in nested workspaces as well. A
folder with the right name alone proves nothing, because a registry can have a
package of that name too.

`exports` and `imports` can hold conditions and stars. Without `exports` the
files count that `main`, `module` and `types` name, and then an index. Which
condition applies depends on who runs the code. If they lead to two sources,
the name leads nowhere.

**From a build output to its source.** A manifest mostly names what a build
writes, such as `./dist/index.js` or `./dist/index.d.ts`. Go on to the source
as in [ADR 0055](0055-build-links.md). `extends`, `references`,
`declarationDir`, `composite` and JavaScript sources now count there too.
Without a `rootDir`, try the folder of the project and the one that all of its
patterns share. An output with two possible sources leads nowhere.

**Be certain before a finding.** A name that leads nowhere is no finding by
itself. A build, a bundler or an installation can still have it. Report
`change.missing-module` only if the name led to a file at the base and nothing
can take its place now. No package from elsewhere may have the name, no file
that exists may count for it, and the lost file must be one that only people
write. TypeScript is, but a build can write any `.js` file.

**Private under any name.** `parts.private-import` of
[ADR 0237](0237-part-rules.md) follows names too. A name that the project
offers is for everybody. That is a package, or an entry of `exports`, `imports`
or `paths` that stands for one file. `@/*` for a whole folder is only another
way to write a path.

**More inputs.** Every `tsconfig*.json`, `jsconfig*.json` and
`pnpm-workspace.yaml` is now part of a review. A project that has them gets a
new snapshot ID and a higher file count. Tests that run with approved data keep
the list of files that are no data, so no approval changes. Contract reviews
still use pinned manifests only.

## Bounds

A name has at most 1,024 bytes. Follow 32 files through `extends`, 256
references and the first 16 targets of an entry in `paths`. A package with more
than 16 files for one name leads nowhere. Patterns get a fixed number of
comparisons for each file and for the project, and the lists of all workspaces
together 64 KiB. None of this stops a review, and a name with more targets
never counts as lost.

## Alternatives

The TypeScript compiler knows all of this, but only with installed packages,
and it would have to run on settings that the change can edit. A lockfile says
which packages of a workspace are really linked. Each tool has its own format,
though, and an old lockfile would lead to the wrong file.

## Limits

- A dependency with a plain version stays outside, even if the tool links it to
  the workspace. npm and Yarn projects often write `*` or a version, and pnpm
  can with `linkWorkspacePackages`. `workspace:` with another name or a path
  stays outside too.
- `extends` from a package, or of a file whose name does not start with
  `tsconfig` or `jsconfig`, is not read. Neither are the aliases of a bundler,
  Babel, Jest or Deno.
- A bundle has a source only if the settings, a declaration or another condition
  lead to it.
- Without a `rootDir`, TypeScript starts at the folder that all files share. An
  output has no source here if the patterns alone don't show that folder.
- The output `a.js` has no source here if a project builds both `a.ts` and
  `a.js`. TypeScript only builds the first.
- Of two patterns with the same text before the star, TypeScript takes the
  first and Alchemi the one with the longer end.
- Old exports of a whole folder that end in `/`, and targets with two slashes,
  lead nowhere.
- Nothing is reported if a change removes an alias or a dependency that files
  still use, or adds an import of an alias that leads nowhere.
- A clone without old files, such as `--filter=blob:none`, needs the settings
  of both commits as well. A review never fetches them.

## Verification and rollback

Run the CLI names, review, index, trace and plan tests, the graph tests and the
suites of [ADR 0055](0055-build-links.md) and [ADR 0085](0085-workspace-links.md).
For a change to the lookup, compare random settings, manifests and workspaces
with TypeScript, Node, npm and pnpm. Look at each difference. Reports have no
new field. The index reads scripts again once, and an older version does the
same when it opens that index.

## Local measurement

TypeScript 5.9.3 with the settings of each project was the reference, on 59,104
names in five projects: Invincible Wrangler, Hono, Zod, tRPC and TanStack Query.

| Result | Names |
| --- | --- |
| The same source | 18,773 |
| No source in the project for either | 40,093 |
| Only Alchemi finds a source, because no build has run or a package is not installed | 235 |
| Only TypeScript finds a source, in a package with several for one name | 3 |
| Two different sources | 0 |

Random settings, manifests and workspaces were compared with the tools
themselves.

| Compared with | Cases | Different |
| --- | --- | --- |
| TypeScript: the files that a project has | 80,000 projects | 0 |
| TypeScript: where `paths` and `baseUrl` lead | 43,840 names that lead to a file | 7 |
| TypeScript: the source of an output with a `rootDir` | 29,844 outputs | 0 |
| Node: where `exports` and `imports` lead | 18,179 names that lead to a file | 53 |
| pnpm: the packages of a workspace | 927 of 8,754 packages | 1 |
| npm: the packages of a workspace | 698 of 6,305 packages | 34 |

Names differ where a star leaves two slashes in a row. Workspaces differ in
patterns for hidden folders. In npm they also differ in patterns after an
exception or with a dot between two slashes.

At one commit of Invincible Wrangler, 1,344 modules looked as if no test
imported them. Now 1,091 do, and no other finding changed. A review of one
commit there took 10.7 s of processor time before and 10.8 s now. Its peak
memory went from 349 to 358 MB. Settings made to be costly, such as 16 targets
for each of 800,000 names, took up to 6 s and 350 MB.

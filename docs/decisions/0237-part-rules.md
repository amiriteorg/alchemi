# ADR 0237 — Check a part against the plan of its team

A team workflow gives each agent a scope to write in and lists the contracts
between them. A scaffold writes the types and leaves functions that only fail.
Three defects come up again and again, and no single file shows them. A part
imports a private file of another one. A function of the scaffold is never
written. The tests of a part replace its own contract, so they pass without it.

## Decision

Add `--plan` to `alchemi gate`. It takes what the workflow agreed on, as JSON
or as a file outside the project, and adds three rules. Without it nothing
changes. The [Arena](../arena.md#rules-for-agent-teams) shows what they find in
recorded team runs and how often they are wrong.

**`parts.private-import`.** A part added an import of a file in the scope of
another part, and no contract names that file. Files that other code already
used at the base are open to everybody. So is what a common step added before
that part delivered anything. A scaffold often leaves a function in a file of
each part. Everybody may use the names that it left there, but not those that
the part added later. The task lists those in `private`. An import that only
names types is fine, because it disappears when the code runs. Tests may share
what was written to help tests.
A name such as `@/db/client` is only another way to write a path, but what a
package or a `tsconfig.json` offers under its own name is for everybody. See
[ADR 0242](0242-names-to-sources.md).

**`parts.open-stub`.** Code that a part has to write still stands in for an
implementation. It says so in an error, or it is a function that only fails.
The second can be meant, so it counts only if somebody else wrote it, such as
the scaffold. Abstract methods, protocols, base classes, helpers that build
an error and small callbacks inside working code are not placeholders. Neither
is what Python only reads for its types below `if TYPE_CHECKING:`, nor a fake
that helps tests, unless a contract names it.

**`parts.untested-contract`.** No test of the part reaches a contract that it
owns and changed. Follow the imports of its tests and stop where a test
replaces a module as a whole. The rule stays silent if a test, or a file that
helps it, could run the code in a way that imports don't show: it starts a
program, calls a server or names the file in a string. A docstring only talks
about a file, unless it has examples for `doctest`.

Code can also load a module without an import statement. If it shows how the
name starts, as in ``import(`./pages/${name}`)``, `import.meta.glob("./*.ts")`
or `import_module(f".{name}")`, every module that this can mean counts as run.
So does the file of a worker, as in `new URL("./worker.ts", import.meta.url)`.
If nothing of a name shows, the rule stays silent.

It also stays silent if anything on the way imports a name that could mean the
project's own code and leads to no known file. That is an alias that only a
bundler knows, a file that a build writes in a way that no settings show, or
one that this review can't read. In JavaScript and TypeScript a name certainly
leads elsewhere only if it is a module of Node, has a scheme such as `node:`,
or a `package.json` around the file takes it from elsewhere. In Python that is
any name whose first part is no folder or module of the project, except Django,
which loads what a setting names.

A file is a test if its path says so, if the plan lists it or if it takes a
test runner such as `vitest` or `pytest` from outside of the project. Settings
can choose any name for a test, for example `price.story.ts`.

**Who answers.** A private import belongs to the part that wrote it. A part
sees only the scaffold, so an import can lead nowhere until the parts are
together. It still belongs to the part that wrote the statement. Whoever joins
the parts may use the files of all of them, and that opens no file to others.

A placeholder and a missing test belong to the part that promised the code, also
on the integrated branch. As long as that part has not delivered, they appear as
a number in `waiting` and do not fail the parts that came first.

A scaffold can also leave a function that no part has to write, because it needs
all of them. Such a placeholder waits too, under the name of whoever left it.
Once a run lists every part of the plan, it belongs to the one who joins them.

**One finding per defect.** `quality.stub` and `testing.no-import` report the
same code with less knowledge. They give way where these rules decide, in files
that did not change as well. Otherwise a placeholder that moves into a fake
would pass for the old one. A placeholder keeps its identity when it moves to a
file that somebody else has to write.

**Closing.** The rules of [ADR 0233](0233-repair-evidence.md) apply. Deleting a
placeholder that others were promised is no repair, so the gate refuses it and
names the file that lost a name. The check of a task carries the few lines of
the plan that it needs. A task of a rule that can give way carries the whole
plan, because any part of it can matter there. A decision has the digest of its
plan. If the plan changes, earlier findings that depend on it are `stale`.

If an earlier finding is still there and this run leaves it to somebody else, it
is `stale` as well. Nobody repaired it.

**An import that only the whole can follow.** The private file can be on the
branch of its own part alone. Then the branch that has the import shows nothing,
before a repair just as after it. So the gate takes such files from the commit
that showed the finding and reads the branch as if it had them. The import stays
open as long as the branch still names the file, in any words and in any file.
For the same reason, deleting the private file repairs no import of it.

Such a repair is measured from the commit that its owner delivered, which the
task has in `origin`. The branch never had the tests and settings of the other
parts, so it can't have removed them. Whatever is the same as in the commit that
showed the finding counts as unchanged. The check of the task names both commits,
as `--from` and `--origin`.

The branch can lack more than the file, for example an alias that another part
added. The commit of the owner then can't show the import either. Its finding is
`stale` there, and its check ends with 2. The parts together still decide.

**The operator owns the plan.** An agent that could edit it could widen its own
scope. Scopes of two parts must not overlap, and contracts of two owners must
not share a file. Fields that the gate doesn't know are ignored, so a workflow
can pass what its planner returned.

## Alternatives

Local rules from [ADR 0052](0052-rule-compiler.md) match one call in one file.
They know neither the plan nor the base nor where an import leads, so these
rules are part of the program. A confirmed private import can become a local
rule afterwards, as in [ADR 0244](0244-boundary-rules.md).

Coverage from a test run would show exactly what the tests run. It would also
execute the code of the change, which this gate never does.

## Limits

Rust has only the placeholder rule. Its paths do not lead to files here. An
import that takes a whole file of the scaffold passes, such as `import *` or
`require`. The gate doesn't look for the names that the code uses from it. A test
that leads to a name which [ADR 0242](0242-names-to-sources.md) can't follow
keeps the third rule silent. A Python project with its packages in a `src`
folder has the same effect, unless its manifest names them for Hatch.

The gate reads no other file from another branch. If a part adds one more import
of a private file that its branch does not have, only the whole reports it.

An assertion that uses a private name has to change with its import. That looks
like a loosened test, so a person decides with `--accept`.

Only the tests and what helps them are searched for programs and servers. A
module of the project that starts a program can still run a contract that this
rule reports.

A test that imports its contract and checks nothing counts as a test of it.
Someone who replaces a loud placeholder with code that quietly does nothing
closes the finding. A test with an unusual name that gets its runner as a
global counts only if the plan lists it.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test plan`, the ADR 0232 suites, the
CLI `parts` unit tests, the adapter `contracts` tests and
`cargo test --locked -p alchemi-core plan`. For a change to a rule, disable
the changed condition and confirm that a test fails. Stop passing `--plan` to
roll back.

## Local measurement

**On projects that are new to the rules.** The rules of commit `5becc09` ran on
16 public projects for the first time. The list was fixed before the first
clone: zustand, jotai, swr, immer, redux-toolkit, fastify, Vue, Vite, requests,
Starlette, Jinja, Werkzeug, attrs, marshmallow, clap and serde. The
[raw numbers](../benchmarks/part-rules.json) name every commit and every
reported placeholder.

| Rule | Compared with | Result |
| --- | --- | --- |
| `parts.private-import` | An independent reader on the TypeScript compiler, on 360 commits of the eight web projects with each touched folder as a part | Both found the same 59. 11 of them are behind an alias. |
| `parts.open-stub` | 361,328 lines of finished code, as if a scaffold had left all of it to a part | 49 reports. 8 name something that is really missing. That leaves 41 false ones, 0.11 in 1,000 lines. |
| `parts.untested-contract` | The modules that 327 test files of zustand, jotai, redux-toolkit and Vue really loaded, with every module as a contract | 21,589 reports on 25,967 pairs of a test file and a module that it did not load. None was wrong. |
| `parts.untested-contract` | The same for 123 test files of the six Python projects | 61 reports, 9 of them wrong, all in attrs. In the other five it reported nothing. |

25 of the 41 false reports are functions that only fail on purpose. They count
only if somebody else wrote them, such as the scaffold. Most of the other 16
refuse a case with a `NotImplementedError` or `unimplemented!()`, and four are
samples for a codemod. An operator can accept such a finding.

attrs loads its own modules by a computed name. The rule follows such names
since. It now reports 15 for attrs, and none of them is wrong. That makes attrs
known code, so this is no new measurement.

In a first comparison the independent reader was wrong about the module format
of a file and about a name that is a type and a value. Only the reader changed.
redux-toolkit was read without two folders, because one has a file over the size
limit and the other one that is not UTF-8. The tests of swr, immer, fastify and
Vite need another runner or a build, so the third rule was not measured there.

**On known code.** These numbers come from code that the rules were written with
or corrected on. They show that the rules read real code and no more than that.

| Rule | Compared with | Result |
| --- | --- | --- |
| `parts.private-import` | An independent reader on the TypeScript compiler, on 378 commits of five projects with each touched folder as a part | Both found the same 51. 17 of them are behind an alias. |
| `parts.open-stub` | 6,649 finished files with 1.9 million lines | No file says that it is not implemented, except one test kit. 14 functions outside test code only fail. They would count if a scaffold had written them. |
| `parts.untested-contract` | The modules that the tests of 31 packages of a monorepo of 9,462 files really loaded, with 943 files as contracts | It reported 77 and was right each time. It stayed silent on 79 others that no test loaded. |
| `parts.untested-contract` | The same for hono, with 50 folders as parts and 5,700 pairs of a part and a file | It reported 4,499 of the 4,692 that the tests of the part never loaded, and none that they did load. |
| `parts.untested-contract` | The same for click, flask and httpx, with 1,819 pairs of a test file and a module | It reported nothing. The first two keep their code in `src`, and in httpx every test loads all of it. |

The first version of the third rule was wrong 305 times on hono. 60 of these
came from imports of a folder, which [ADR 0238](0238-folder-imports.md) follows
since, and 231 from code that [ADR 0240](0240-grammar-gaps.md) made readable.
The other 14 came from tests with JSX, where only a comment names the module
that runs. The rule was also wrong 14 times on the monorepo, where tests with
names such as `price.story.ts` run the code. Such a file counts as a test since.

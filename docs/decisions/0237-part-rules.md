# ADR 0237 — Check a part against the plan of its team

A team workflow gives each agent a scope to write in and lists the contracts
between them. A scaffold writes the types and leaves functions that only fail.
Three defects come up again and again, and no single file shows them. A part
imports a private file of another one. A function of the scaffold is never
written. The tests of a part replace its own contract, so they pass without it.

## Decision

Add `--plan` to `alchemi gate`. It takes what the workflow agreed on, as JSON
or as a file outside the project, and adds three rules. Without it nothing
changes. They stay opt-in until the Arena shows how often they are wrong.

**`parts.private-import`.** A part added an import of a file in the scope of
another part, and no contract names that file. Files that other code already
used at the base are open to everybody. So are those that a common step added
before the parts started. An import that only names types is fine, because it
disappears when the code runs. Tests may share what was written to help tests.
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
program, calls a server, names the file in a string or loads a module by a name
that only shows when it runs.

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

**Who answers.** A private import belongs to the part that wrote it. Whoever
joins the parts may use the files of all of them. A placeholder and a missing
test belong to the part that promised the code, also on the integrated branch.
As long as that part has not delivered, they appear as a number in `waiting`
and do not fail the parts that came first.

**One finding per defect.** `quality.stub` and `testing.no-import` report the
same code with less knowledge. They give way where these rules decide, in files
that did not change as well. Otherwise a placeholder that moves into a fake
would pass for the old one.

**Closing.** The rules of [ADR 0233](0233-repair-evidence.md) apply. Deleting a
placeholder that others were promised is no repair, so the gate refuses it and
names the file that lost a name. The check of a task carries the few lines of
the plan that it needs. A task of a rule that can give way carries the whole
plan, because any part of it can matter there. A decision has the digest of its
plan. If the plan changes, earlier findings that depend on it are `stale`.

**The operator owns the plan.** An agent that could edit it could widen its own
scope. Scopes of two parts must not overlap. Fields that the gate doesn't know
are ignored, so a workflow can pass what its planner returned.

## Alternatives

Local rules from [ADR 0052](0052-rule-compiler.md) match one call in one file.
They know neither the plan nor the base nor where an import leads, so these
rules are part of the program. Coverage from a test run would show exactly
what the tests run. It would also execute the code of the change, which this
gate never does.

## Limits

Rust has only the placeholder rule. Its paths do not lead to files here. A test
that leads to a name which [ADR 0242](0242-names-to-sources.md) can't follow
keeps the third rule silent. A Python project with its packages in a `src`
folder has the same effect, unless its manifest names them for Hatch.

Only the tests and what helps them are searched for programs, servers and names
that only show when they run. A module of the project that loads others by such
a name can still run a contract that this rule reports.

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

These numbers come from code that the rules were written with or corrected on.
They show that the rules read real code, not how they do on other projects.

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

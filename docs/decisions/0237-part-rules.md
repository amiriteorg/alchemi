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

**`parts.open-stub`.** Code that a part has to write still stands in for an
implementation. It says so in an error, or it is a function that only fails.
The second can be meant, so it counts only if somebody else wrote it, such as
the scaffold. Abstract methods, protocols, base classes, helpers that build
an error and small callbacks inside working code are not placeholders. Neither
is a fake that helps tests, unless a contract names it.

**`parts.untested-contract`.** No test of the part reaches a contract that it
owns and changed. Follow the imports of its tests and stop where a test
replaces a module as a whole. The rule stays silent if a test could run the
code in a way that imports don't show: it starts a program, calls a server,
names the file in a string or uses an alias that leads to no known file.

**Who answers.** A private import belongs to the part that wrote it. Whoever
joins the parts may use the files of all of them. A placeholder and a missing
test belong to the part that promised the code, also on the integrated branch.
As long as that part has not delivered, they appear as a number in `waiting`
and do not fail the parts that came first.

**One finding per defect.** `quality.stub` and `testing.no-import` report the
same code with less knowledge. They give way where these rules decide.

**Closing.** The rules of [ADR 0233](0233-repair-evidence.md) apply. Deleting a
placeholder that others were promised is no repair, so the gate refuses it and
names the file that lost a name. The check of a task carries the few lines of
the plan that it needs. A decision has the digest of its plan. If the plan
changes, earlier findings that depend on it are `stale`.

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

Rust has only the placeholder rule. Its paths do not lead to files here.
Imports of a workspace package by its name count as public, and `exports` with
conditions, `pnpm-workspace.yaml` and `paths` of a `tsconfig.json` are not
followed. A test that uses such an alias keeps the third rule silent.

A test that imports its contract and checks nothing counts as a test of it.
Someone who replaces a loud placeholder with code that quietly does nothing
closes the finding. A test with an unusual name counts only if the plan lists
it.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test plan`, the ADR 0232 suites, the
CLI `parts` unit tests, the adapter `contracts` tests and
`cargo test --locked -p alchemi-core plan`. For a change to a rule, disable
the changed condition and confirm that a test fails. Stop passing `--plan` to
roll back.

## Local measurement

These numbers come from the code that the rules were written with. They show
that the rules read real code, not how they do on other projects.

| Rule | Compared with | Result |
| --- | --- | --- |
| `parts.private-import` | An independent reader on the TypeScript compiler, on 100 commits of a monorepo of 9,462 files with each touched folder as a part | It found all 23 and reported one more, a file that others already use by its package name. |
| `parts.open-stub` | 6,649 finished files with 1.9 million lines | No file says that it is not implemented, except one test kit. 14 functions outside test code only fail. They would count if a scaffold had written them. |
| `parts.untested-contract` | The modules that the tests of 29 packages really loaded, with 943 files as contracts | It reported 89. The tests never loaded 75. The other 14 are story files, which are tests with an unusual name. It stayed silent on 81 that no test loaded. |

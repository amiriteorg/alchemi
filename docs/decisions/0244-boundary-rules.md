# ADR 0244 — Turn a private import into a local rule

The rules of [ADR 0237](0237-part-rules.md) need the plan of a team run. The plan
ends with the run, and a later change can import a private file without anybody
noticing. [Local rules](0052-rule-compiler.md) stay with the project, but they
only came from findings of `inspect`.

## Decision

Add `alchemi rules boundary`. It takes a JSON decision of the gate, its plan and
the IDs of accepted `parts.private-import` findings, and makes one local rule:
only the part that owns this file may import it.

**Say what is private.** A common step can share a file to which the owning part
adds names later. The gate already told these names apart. Now a task has them
in `private`, next to the file, and its action lists them. No names means that
all of the file is private. There is no `private` for an import that takes
everything from a file which a common step only extended, because nobody can tell
what it uses. The names of types are left out, as they never count.

**Read the import again.** The decision says which finding is meant and what is
private. The import, its line and the scope come from the commit and the plan.
A decision about another plan, an import that is not there and a refused repair
give no rule. The usual proof applies: 2 to 32 distinct places, or one with a
postmortem reference. All of them lead to one file. A rule has the private names
of every accepted import. If one of them is about the whole file, so is the rule.

**Keep the format closed.** The new pattern shape `private-import` has the path
in `symbol`, the scope in `within` and the names in `names`. Empty lists are left
out, so older rules keep their IDs. Every rule carries an import that it has to
find, and one that only names a type and that it must not find. With names, it
must not find an import of another name either.

**Follow a path and nothing else.** A local rule reads one file at a time. It
knows a relative import, and in Python also one from the root of the project. An
accepted import that uses an alias or the name of a package gives no rule,
because the rule would miss the next one. Several rules can name one file.

## Why the other two rules stay with the plan

Who has to replace a placeholder depends on the plan. Without one, the review
already reports each new placeholder as `quality.stub`. Whether a test runs a
contract depends on all the files between them, and one file can't show it.

## Limits

An alias, a package name or a file that hands on the names gets around the rule.
A rule for a whole file also reports an import of a type that isn't marked as
one, because that file isn't read. An import of the whole module passes a rule
with names. The path of a Python file has to be a plain module name, and an
`__init__.py` can't be private, because Python runs it for every module below.

`scan` also lists an import that a test outside of that part always had. A Git
review counts it as an existing finding. If the parts of the code move, retire
the rule by deleting its file.

Older versions reject the new shape and every review that finds it in the base.
Upgrade all of them before merging a rule.

## Verification and rollback

Run `cargo test --locked -p alchemi-compiler`, the CLI rules and plan tests and
the suites of [ADR 0052](0052-rule-compiler.md). Compare random imports with the
names that their files really have. To roll back, delete the rules with this
shape first, then revert the command. `private` in a decision is an extra field.

## Local measurement

390 random repositories had 14,040 imports of files that were private, shared or
shared in part, in TypeScript and Python. The decision was right about each of
them, and so was its `private`. 2,088 rules came from their findings. They were
right about all 10,440 later imports of the same files.

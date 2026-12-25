# ADR 0247 — Review Rust packages, errors and unsafe code

Alchemi and the Wrangler consist of Rust and TypeScript, but a review knew only
two rules for Rust, and both are about tests. Three kinds of defects stayed out
of sight:

- Cargo turns on the features of a whole workspace together. A package that
  forgets to ask for one compiles there and fails alone.
- `unwrap` on a file ends the program of whoever uses the library. `let _ =` in
  front of a write hides that nothing was saved.
- The compiler never asks why unsafe code is right.

## Decision

Add seven rules. They read the sources and the manifests of a snapshot, and all
of their findings ask for a review.

| Rule | What it reports |
| --- | --- |
| `cargo.undeclared-feature` | A condition asks for a feature that `Cargo.toml` does not declare |
| `cargo.ungated-dependency` | Code uses an optional dependency that some builds of it do not have |
| `cargo.missing-feature` | Code uses a part of another local package that only a feature adds, and its own manifests never turn that on |
| `quality.panic-on-error` | A function panics if a file, a program, a socket or a text from outside is bad |
| `quality.dropped-error` | A write, a copy or a rename fails and nobody learns of it |
| `quality.unexplained-unsafe` | An unsafe block or `unsafe impl` has no comment that says why it is right |
| `quality.unsafe-contract` | A public unsafe function or trait does not say what a caller has to do |

**Which builds have some code.** Find the targets of each package as Cargo does,
and follow their modules to the files. Code has the conditions of its own `cfg`
attributes and of every module around it. The second and the third rule only
report what a build surely has and surely lacks. The second tries all
combinations of up to 12 features and systems at once. Whatever nobody can see
keeps both silent: a `cfg` that only a script or a flag sets, a build script
that turns on features, code below an unknown attribute macro, `pub use a::*` or
a macro that can write items. A build script that refuses some choice of
features also keeps the second rule silent for its package.

**Which features a build has.** For the third rule, follow Cargo from the
package that has the code. Its own features count as on, since anybody can ask
for them. Each package adds what it asks of others, with `default`, `dep:a`,
`a/b`, `a?/b` and what a member takes from its workspace. With resolver 2 and 3,
tests and everything that runs during a build have features of their own.

**One finding for one broken build.** A build that already fails in a file does
not fail any more with a second use. So the second and the third rule report
each cause once in a file, and moving the code keeps the finding. A manifest can
also break a file that nobody touched. The gate gives this to whoever changed
the manifest.

**Errors.** A table names the operations: files, the current folder, sockets,
programs and the parsers of JSON, TOML, YAML and RON. A lock, a number, a text
inside of the program or one that it just wrote is not from outside.

A function may panic if it says so, with a `# Panics` section, in its name or in
a comment next to the call. Without that, a function that returns a `Result`
should return the error, and so should any function of a library. Whoever writes
`panic!` instead of `unwrap` has decided that the program ends. A function
without a `Result` may do that for its own package. Others can't know, so a
public one still has to say it.

A comment also settles a failed write, and so does documentation that calls it a
best effort. Creating a folder and removing something don't count there, because
the next step fails anyway or nothing is lost. Undoing a step in a branch that
returns an error doesn't count either.

**Unsafe code.** A comment counts if it is right above the statement or inside
of it and has a word about safety, such as "valid", "aligned" or "guaranteed".
It can speak for several statements in a row. Code in an unsafe function can
rely on what its callers promised, so only the function needs an explanation.

**Tests and build scripts.** The last four rules leave code alone that only
tests or builds something. That is code below `cfg(test)`, the files of tests,
examples, benchmarks and build scripts, and a library that only tests use and
whose folder says so, such as `test-support`.

A build script has no better way to report an error than to panic. So a package
for build scripts may do that too, in a function that returns no `Result`. Its
name ends in `-build`, or no other code of the workspace needs it. The same goes
for code behind a feature `build`.

A file with more findings than an inventory can hold is usually generated. The
error now names the folder that has most of them, so an operator can exclude it.

## Bounds

One pass reads a file. It expands no macro and does not call itself. The facts
that only count for a whole package are kept with the file, so the
[base server](0236-base-server.md) shares them and counts their memory. The
second and the third rule have a budget of steps for a whole project, and no
real one needed a hundredth of it. They report nothing after that. A file counts
in up to 8 targets and a module up to 64 levels deep.

## Alternatives

Cargo and Clippy know more. They also compile the project with all of its
dependencies and run its build scripts and macros. That needs a guest and takes
minutes, while a gate decides about each part in seconds. Where a CI can do it,
`cargo hack check --each-feature` is the better answer to the first three rules.

`clippy::undocumented_unsafe_blocks` asks for the word `SAFETY:`. Much code
gives its reason without it, and that is fine here.

Only types could tell that `out.write_all(..)` writes to a file. Without them
the name mostly stands for a vector, a pipe or the terminal, so it doesn't
count.

## Limits

The rules say nothing about:

- a file, a pipe or a program that is already open, and any operation that is
  not in the table
- code in the macros of other packages
- names from a module that also has a macro as an item, a foreign block or
  `pub use a::*`
- unsafe functions that a trait declares
- files that no target leads to, and modules behind a symbolic link
- conditions with more than 12 names
- a feature that a manifest doesn't declare, if the build script of the package
  can turn on features or puts the name of a condition together

With resolver 1 the features of tests and build scripts count for all code, as
in Cargo. A package that others replace with `[patch]` is not judged, because
they can ask for more.

The third rule takes for granted that somebody builds a package alone. A project
where this never happens can pass `--advisory cargo.missing-feature`.

A comment is no proof. "This is always fine" passes.

## Verification and rollback

Run the adapter tests `rust_rules` and `rust_forms`,
`cargo test --locked -p alchemi-graph cargo`, the CLI tests `cargo`, `review`,
`gate` and `serve`, `node --test tools/github-org.test.mjs` and the MCP tests.
For a change to a rule, disable the changed condition and confirm that a test
fails. For a change to the first three, take features from the manifests of real
workspaces and compare the findings with `cargo check`.

No report gets a new field, so a rollback needs nothing in a project. An older
MCP server refuses stored labels for the new rules.

## Local measurement

These numbers come from the 1,342 packages and 32 projects that the rules were
developed with. They say nothing about how often a rule is right elsewhere.

We took one feature at a time from the manifests of 11 workspaces, 158 in all,
and compared the third rule with `cargo check` for that package alone. 39 builds
failed because a path led nowhere. The rule named 21 of them. The names in the
other 18 come from a macro or `pub use a::*`. It named none of the 102 packages
that failed for another reason or not at all. The remaining 17 did not compile
before the change either.

24 workspaces with 1,993,530 lines got 33 findings from the first five rules. We
read all of them, and each was right about the code. The two rules for unsafe
code had 990 findings there.

A list of all findings takes about 20 percent more CPU time for a Rust
workspace. That is 0.1 seconds on average, with up to 7 MB more memory.

## Projects that were new to the rules

The rules stayed as they are in commit `9d55d5a`. Before the first download, a
protocol fixed the samples, what counts as the truth for each rule, and that all
numbers get published. No project comes from the development data or shares a
repository with it.

- **120 packages.** The 3,000 most downloaded packages of crates.io in random
  order (seed 20261224), one for each repository. 1,126,691 lines.
- **45 workspaces.** The Rust repositories with the most stars on GitHub, no
  larger than 200 MB, with their members in the manifest at the root. 13,574,781
  lines.

Every build ran offline in a container. A project that didn't compile there only
counts for what needs no build.

| Rule | What counts as the truth |
| --- | --- |
| `cargo.undeclared-feature` | `unexpected_cfgs` of rustc. For misses, take one declared feature out of each manifest. |
| `cargo.ungated-dependency` | A build that has the conditions of the code and lacks the feature. For misses, take away one condition and build without features and with each single one. |
| `cargo.missing-feature` | `cargo check` for one package. For misses, take away one request for a feature of another member. |
| The rules for errors | A reader. For misses, Clippy's `disallowed_methods` names each call that returns an `io::Result`, and a reader looks at the ones that are unwrapped or dropped. |
| The rules for unsafe code | Clippy's `undocumented_unsafe_blocks` and `missing_safety_doc`, and a reader for a random 100 of the other reports |

The [Arena](../arena.md#rust-projects-that-were-new-to-the-rules) has the
results. Three things stand out:

- The first two rules made no wrong report and found nine and eight of ten gaps.
  Most misses of the first one come from a build script that prints some
  `rustc-cfg`, which silences the rule for the whole package.
- The third rule finds much less than in the development data, about one gap in
  five. Popular libraries hand their names on with `pub use a::*`, and a rule
  that can't follow this says nothing.
- 17 of the 114 reports about dropped errors concern a step that is undone after
  a failure, and the function returns that failure.

23 of the files didn't parse, nine of them in Tauri. One reader gave all labels
and also wrote the rules. Whoever changes a rule because of these numbers can't
use the same projects to show that it got better elsewhere.

## What the first run changed

Many reports about errors had a cause that a rule can see. After the first run
was published, we changed the rules for these:

- An explicit `panic!` inside of a package, a package for build scripts, a text
  that the program wrote itself, a step that is undone after a failure and a
  documented best effort are fine now.
- `env::current_dir`, `Child::wait_with_output` and `_ = write()` count too.
- A build script silences the first rule only if it can turn on a feature, not
  for any condition. One that refuses features silences the second.
- The name of a rule in a directive for a linter is no reason for unsafe code.

The same projects show what that did. A reader also judged the 25 new reports.

| Reports about errors | All | Worth a change | Fine as it is | Wrong |
| --- | ---: | ---: | ---: | ---: |
| First run | 223 | 130 | 67 | 26 |
| Now | 192 | 145 | 35 | 12 |

Four reports that we had called worth a change are gone. Two of these labels
were wrong, because the documentation calls the write a best effort. The other
two are a loss: the error that the function returns names the place of a log,
but moving the log there can have failed.

Of the removed features and conditions, the first rule finds 155 (151 before)
and the second 79 (77). The third names 91 of the 970 removed requests, not only
81. We read the code behind the ten new ones, but no build confirmed them.
Nearly all are in SurrealDB, which takes too long to build. None of the earlier
ones got lost.

These projects gave the ideas, so they can't show how often the rules are right
elsewhere. The Arena keeps the numbers of the first run.

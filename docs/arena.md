# Arena · 0.2.0 development benchmarks

**Alchemi found 25 of 26 focused Jest test sites.** The
[previous run](https://github.com/amiriteorg/alchemi/blob/669c23c4a0ceaf52513d3bdf5285fda88f4ffca7/docs/arena-jest.json)
found four on the same corpus. The scanner now recognizes bracket access,
parameterized tests, focused shorthands and explicit Jest aliases. The
remaining miss is `context.only()` with a custom alias configured outside
the [source snippet](../fixtures/arena/jest/cases.json).

## Static review

| Corpus | Lines | Matched | Missed | Extra | FP/KLoC | p50 (µs) | p95 (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Jest focus](arena-jest.json) | 54 | 25 | 1 | 0 | 0 | 232 | 253 |
| [Web](arena.json) | 43 | 13 | 0 | 0 | 0 | 154 | 175 |
| [Specialists](arena.json) | 88 | 8 | 0 | 0 | 0 | 248 | 273 |
| [Rust tests](arena-rust.json) | 90 | 5 | 0 | 0 | 0 | 286 | 302 |
| [Rust packages](arena-cargo.json) | 539 | 25 | 2 | 0 | 0 | 58077 | 59431 |
| [Team runs](arena-parts.json) | 5055 | 10 | 0 | 0 | 0 | 145648 | 146966 |

Each link opens the raw measurements. Matched means the rule, file and
starting line agreed with a label. Each label can match once. Extra reports
count as false positives. FP/KLoC scales those extras to 1,000 lines.
The small samples limit what zero false positives can tell us about other
projects.

Each reference run used a release build on macOS and Apple silicon with
18 available threads. The median and 95th percentile cover 21 timed passes
over the **whole corpus** after one warm-up. They include parsing and
analysis in memory. Startup, disk I/O, fixture decoding and writing JSON are
outside the timer. These separate runs are regression baselines. Compare
only the same corpus ID and comparable environments.

On the same Mac, 0.1.0 needs 212 µs for the Rust tests and 0.2.0 needs 286. The
new version also reads each Rust file for [seven more rules](#rules-for-rust-packages).

### Where the Jest labels come from

The [upstream focused-test suite](https://github.com/jest-community/eslint-plugin-jest/blob/0206a8aaa1f8bc31a5bec051cb6c51d043637566/src/rules/__tests__/no-focused-tests.test.ts)
from eslint-plugin-jest 29.0.1 provides 14 valid snippets and 25 invalid
snippets. One has two errors. Alchemi scored all 39, including a repeated
example and a global alias with no binding in the snippet. It reads syntax
without loading Jest settings or running tests. The unresolved alias counts
against recall. The other corpora use Alchemi's own labels. Their
results are kept separate. [ADR 0212](decisions/0212-focused-tests.md)
records the additional time spent recognizing focused calls.

A separate [CLI regression test](../crates/alchemi-cli/tests/scan.rs)
scans the same 39 files twice. The default scan matches 25 sites.
[Declaring `context` as `describe`](../README.md#declare-jest-global-aliases)
matches all 26. Neither scan produces extra findings. Only the default
run contributes to the table above. Reproduce the comparison with
`cargo test --locked -p alchemi-cli --test scan jest_globals_replay`.

## Merged pull requests

What does a review say about changes that were good enough to merge? We asked it
about every pull request of two projects, each compared with the commit that it
went into. Nearly all of those in `invincible` name a coding agent as co-author.
That project is a fork, and pull requests that only bring in upstream's work are
left out. Lines count JavaScript, TypeScript, Python and Rust.

| Project | Merged | Added lines | No finding at first | No finding now |
| --- | ---: | ---: | ---: | ---: |
| [alchemi](https://github.com/amiriteorg/alchemi) | 203 | 85501 | 174 | 189 |
| [invincible](https://github.com/amiriteorg/invincible) | 321 | 138851 | 268 | 280 |

Then a reader looked at the code behind each finding:

- **Worth it.** Somebody should act. No test runs the code, or an error changes
  what the program reports and nobody hears of it.
- **Meant.** The finding is true, and the author had a reason. A comment in the
  empty handler gives it, a test starts the file as a program, or the file only
  moved.
- **Wrong.** The code doesn't do what the finding says.

| Rule | Findings | Worth it | Meant | Wrong | Now |
| --- | ---: | ---: | ---: | ---: | ---: |
| `testing.no-import` | 87 | 39 | 48 | 0 | 87 |
| `quality.empty-catch` | 69 | 6 | 63 | 0 | 24 |
| `change.removed-export` | 32 | 0 | 32 | 0 | 2 |
| `alchemi.security.credential-literal` | 10 | 0 | 3 | 7 | 10 |
| `alchemi.security.dynamic-code` | 1 | 0 | 1 | 0 | 1 |
| `change.removed-test` | 1 | 0 | 1 | 0 | 0 |
| `quality.stub` | 1 | 0 | 1 | 0 | 1 |

**What came of it.** Nobody has to look at an
[empty handler with a reason](decisions/0253-reasons-in-handlers.md), at
[code that moved](decisions/0254-moved-code.md) or at a
[name that nobody can miss](decisions/0255-names-nobody-misses.md), so the review
no longer reports them. 125 of the 201 findings are left, and all 45 that are
worth it are still there.

These pull requests gave the ideas, so they can't show how it does elsewhere. In
4,143 commits of 23 public projects the findings for names that are gone fell
from 3,855 to 1,260, and
[we found where the others went](decisions/0254-moved-code.md#local-measurement).
Then eight applications lost 201 of their 741 findings, and
[none of those names was still needed](decisions/0255-names-nobody-misses.md#local-measurement).

One reader gave all of the labels, and it is the coding agent that also works on
the rules. The [raw list](benchmarks/merged-pulls.json) has every place with its
reason, so anybody can disagree. Nobody knows what the reviews missed here.
[ADR 0252](decisions/0252-merged-pulls.md) says how to repeat the replay.

## Rules for Rust packages

A feature that only another package turns on, a file that is missing in
production, a pointer that lives too short: a normal build passes with all of
these. [Seven rules](decisions/0247-rust-packages.md) look for them in the sources
and the manifests of a project.

### Planted defects in a workspace

A [workspace of five packages](../fixtures/arena/cargo/workspace.txt) keeps a log
of tides. It compiles with every set of its features, and the rules report
nothing in it. [23 changes](../fixtures/arena/cargo/seeds.json) then plant one
defect each: a manifest no longer asks for a feature, a module loses its
condition, a library panics if a file is missing, the comment on an unsafe block
is only about speed. Some show in more than one place, so there are 27 labels.

The labels come from the planted code. `rustc` or Clippy names the line of every
one, in some build with some lint turned on. Five of the changes break the build
of a package, but not `cargo check --workspace --all-targets`.

**The first run found 24 of the 27.** Files that `OpenOptions` opens were missing
from the rules and are in now. The two that are left write to a file that is
already open. `log.write_all(line)` looks the same for a file, a vector and the
terminal, and only the types tell. One author wrote the workspace, the defects
and the rules, so this corpus guards what works now. It says little about other
projects.

### Rust projects that were new to the rules

The rules of commit `9d55d5a` read 165 projects for the first time: 120 packages
drawn from the 3,000 most downloaded ones, and the 45 workspaces with the most
stars on GitHub. Together they have 14,701,472 lines. How to draw and judge them
was written down before the first download, and all of the numbers are here.

| Rule | Reports | Read | Worth a change | Fine as it is | Wrong | FP/KLoC |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `cargo.undeclared-feature` | 30 | 30 | 30 | 0 | 0 | 0 |
| `cargo.ungated-dependency` | 43 | 43 | 43 | 0 | 0 | 0 |
| `cargo.missing-feature` | 0 | 0 | 0 | 0 | 0 | 0 |
| `quality.panic-on-error` | 109 | 109 | 68 | 22 | 19 | 0.0013 |
| `quality.dropped-error` | 114 | 114 | 62 | 45 | 7 | 0.0005 |
| `quality.unexplained-unsafe`, `quality.unsafe-contract` | 10365 | 100 | 99 | 0 | 1 | about 0.0063 |

- **Worth a change.** The code does what the finding says, and it should not.
- **Fine as it is.** The finding is true, and the author had a reason that the
  rule can't see. The function belongs to a build script, for example, or the
  dropped error came from undoing a step that had failed already.
- **Wrong.** The code doesn't do what the finding says. In 12 of these 26 cases
  only tests use the code.

A build or a reader confirmed each finding of the first two rules. For the rules
about unsafe code a reader took a random 100 of the 9,252 that Clippy doesn't
have.

What did they miss? For the first three rules we broke the projects, one
manifest or one condition at a time, and compared the findings with what Cargo
and the compiler say. For the others, Clippy knows the types or looks for the
same.

| Rule | Compared with | Found | Missed |
| --- | --- | ---: | ---: |
| `cargo.undeclared-feature` | features that a manifest no longer declares | 151 | 13 |
| `cargo.ungated-dependency` | removed conditions that break some build | 77 | 17 |
| `cargo.missing-feature` | removed requests that break the build of one package | 48 | about 186 |
| `quality.panic-on-error`, `quality.dropped-error` | calls of `std::io` that somebody should handle | 58 | about 67 |
| `quality.unexplained-unsafe` | reports of Clippy's `undocumented_unsafe_blocks` | 1136 | 40 |
| `quality.unsafe-contract` | reports of Clippy's `missing_safety_doc` | 2 | 0 |

**The third rule finds about one gap in five.** It says nothing about a module
with `pub use a::*`, and many libraries hand their names on that way. In the
projects that it was developed with, it found about half. Its number comes from
a sample: we built every gap that the rule named and up to eight others in each
workspace. With 95 percent certainty it missed between 146 and 244.

**The two rules for errors find about half.** They miss a write to a file that
is already open, and functions that their table didn't have, such as
`current_dir`. For the workspaces a reader took 127 of 1,128 calls, so their
number is an estimate as well.

**The rules have changed since,** because of these reports. In the same projects
the two rules for errors now make 192 reports instead of 223, and 12 are wrong
instead of 26. Whoever knows the projects can do better there, so
[that comparison](decisions/0247-rust-packages.md#what-the-first-run-changed)
says little about others, and the tables keep the first run.

One reader gave all of the labels, and it is the coding agent that wrote the
rules.
[ADR 0247](decisions/0247-rust-packages.md#projects-that-were-new-to-the-rules)
describes the method. The [raw numbers](benchmarks/rust-rules.json) list every
project with its version, every finding that somebody read and every change.

## Rules for agent teams

Several agents can build one change in parts. If the gate knows
[the plan of such a team](gate.md#check-what-the-parts-agreed-on), three more
rules check what the parts agreed on. Do they find what a team leaves behind,
and how often are they wrong about code that is fine?

### Planted defects in recorded runs

Coding agents built two small projects in parts for this corpus:
[billing-kit](../fixtures/arena/parts/billing-kit/task.md) in TypeScript and
[jobwatch](../fixtures/arena/parts/jobwatch/task.md) in Python. Arena keeps the
code of every step. It asks the gate about each part and about the joined code,
as a team workflow does. On the code as delivered, the rules report nothing.

Then six defects go in by hand:

- `pricing` imports a function that `calendar` added for itself.
- `runner` imports a private name that is only there once the parts are joined.
- `render` and `runner` each leave one function as the scaffold wrote it.
- Nobody finishes a function of the scaffold that belongs to no part.
- The test of `history` runs a stand-in instead of the code that it promised.

A seventh change looks like the first one, but the scaffold offers that name to
everybody. Reporting it would be a mistake. Four defects count at their part and
again in the joined code, and two show only there. That makes ten labels. Each
names who has to repair it. A finding for somebody else is a miss and an extra
report.

**The first run found seven of the ten.** One rule took a docstring for a use of
the code, and one credited an import to the wrong author. Both are fixed. So
this corpus guards what works now. It says little about other projects.

The agents were Claude Sonnet 5.6 models with the
[prompts of a real workflow](https://github.com/amiriteorg/invincible/tree/584f38404/fork/workflows),
but each step was started by hand. Both planners first wanted to keep the task
in one piece and were told to split it. The workflow's own check refused both
first plans, and the planners corrected them.

The gate's ordinary rules are not part of these numbers. They report two places
in the delivered Python code, and we see no defect there. The cleanup of a test
ignores named errors on purpose, and tests start a `__main__.py` as a program
instead of importing it.

### Projects that were new to the rules

The rules of commit `5becc09` ran on 16 public projects for the first time. The
list was fixed before the first clone. A report is wrong if the code is fine.
Lines count code outside of tests.

| Rule | Sample | Lines | Reports | Wrong | FP/KLoC | Missed |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `parts.private-import` | 360 commits of 8 web projects | 219392 | 59 | 0 | 0 | 0 |
| `parts.open-stub` | finished code of 16 projects | 361328 | 49 | 41 | 0.11 | not known |
| `parts.untested-contract` | 327 test files of 4 web projects | 122112 | 21589 | 0 | 0 | 4378 |
| `parts.untested-contract` | 123 test files of 6 Python projects | 68752 | 61 | 9 | 0.13 | 1116 |

The second rule read finished code as if a scaffold had left all of it to a
part. Most wrong reports are functions that only fail on purpose. The third
rule was asked about each test file with every module as its contract. It stays
silent when it can't be sure, so it misses more than it gets wrong. All nine
wrong reports came from attrs, which loads its modules by computed names. The
rule follows these since and now reports 15 there, all of them right.

[ADR 0237](decisions/0237-part-rules.md#local-measurement) names the projects and
describes each comparison. The [raw numbers](benchmarks/part-rules.json) list
every commit and every reported placeholder.

## Verified repairs

All three [seeded fixes](arena.json) passed project tests and extra examples
withheld from generation. A deliberately overfitted shipping fix passed the
visible case and failed the extra case. The repair report records image
IDs, baseline and patch IDs, proposal counts and wall time including guest
startup. These public fixtures cannot establish a fix rate on unseen repos.

## Reproduce

From the repository root with the pinned Rust toolchain, run each command
separately. The Jest and the Cargo command currently exit **1** and print the
differences. Exit **2** means the measurement could not be completed.

```sh
make build
target/release/alchemi arena run --observations
target/release/alchemi arena run --specialists --observations
target/release/alchemi arena run --rust --observations
target/release/alchemi arena run --jest --observations
target/release/alchemi arena run --cargo --observations
target/release/alchemi arena run --parts --observations
```

The [repair benchmark](../README.md#benchmark-verified-repairs) also needs
local Node and Python images and a Docker socket. See
[ADR 0211](decisions/0211-independent-arena.md) for corpus provenance,
the release refresh procedure and regression checks.

# ADR 0235 — A gate run reads its base once

[ADR 0232](0232-commit-gate.md) compares every listed commit with one base.
Each comparison read, parsed and linked the whole base and the whole commit
again. The gate of a branch with five parts cost as much as six reviews, and
its memory grew by a full copy of the project per part.

## Decision

Separate what one file shows from how files connect.

**Read.** Findings, functions and import names of a file depend on its path,
its text and the rules of the run. Keep them for the base while the run lasts.
For another commit, read only the files that differ. An import of a package
stays in the list, because only the manifests of a commit tell which packages
are local there.

**Link.** Never reuse a link. For every commit, resolve all imports against
its own paths and manifests, then compute test reach and the findings that
depend on it. This replaces the paired walk of [ADR 0223](0223-paired-syntax.md).
It also removes the separate path for a changed `package.json`, since every
comparison now takes that path. A base that is a generator's template is
linked again with its value filled in.

**Git.** List every commit completely. Load a file only if the base has
another object at that path. All limits still count every file, also those
that were not loaded.

**Memory.** All commits share the text and the facts of the base. A commit
keeps its own files and its findings. Only the head keeps its import graph,
which tells what a task affects.

Nothing is stored on disk or kept for the next run. A review with one base and
one head follows the same path. Reports and decisions do not change.

## Limits

A further commit still lists and links the whole project. That takes about
0.1 seconds and 6 MB in a repository with 41,557 files. `alchemi review` still
loads both snapshots, because its report carries a digest of each.

## Verification and rollback

Run the ADR 0232 and ADR 0222 suites and the CLI `layer` and `syntax` unit
tests. They cover a manifest that changes the links of an unchanged file, a
file that is gone, a template, the head's graph in any order of parts and the
size limit over files that no part changed. Revert this change to read every
commit separately. There is no state to migrate.

## Local measurement

Compared with the build before this change on an Apple M5 Pro with macOS
27.2.1. `alchemi gate` ran on a TypeScript monorepo of 9,462 source files, or
on a copy with 40 generated part branches. Medians of three runs, with the
same decision each time:

| Gate run | Seconds before / after | Peak MB before / after |
| --- | ---: | ---: |
| One commit | 3.8 / 3.2 | 310 / 181 |
| Five parts and the merged head | 19.7 / 3.7 | 964 / 217 |
| 40 parts and the merged head | not run / 7.8 | not run / 443 |

`alchemi review` did not get slower in the paired benchmark of ADR 0223
(3,000 files 330 / 328 ms, 30 files 97 / 98 ms, 1,501 files with a large one
227 / 229 ms). Both builds gave the same output for 42 commands on real
commits and for 5,000 commands on random histories with merges, renames,
workspaces, templates and installed rules.

# ADR 0055 — Trace tests through build outputs and embedded scripts

[ADR 0242](0242-names-to-sources.md) now covers what TypeScript settings say. It
follows inheritance, references, aliases, declarations and JavaScript sources.

## Context

A test importing `../dist/price.js` can exercise `src/price.ts` even when
the checkout contains no generated JavaScript. Cargo integration tests
can exercise a Python helper by invoking a binary that embeds the script.
Missing those links hid affected tests and produced spurious import
advisories in Alchemi's own review of PR #18.

## Decision

Resolve each side of a static Git review from its own selected files,
including nested `tsconfig.json`, `Cargo.toml` and Rust sources. Share the
resolver with [index](0046-incremental-graph.md) and
[inspect](0047-specialist-review.md). Treat metadata as data. Never load a
plugin, follow a remote reference, run Cargo, expand macros or compile the
reviewed project. Keep the existing execution snapshots for `--spec`,
audit, challenge and repair.

- Follow the [TypeScript output layout](https://www.typescriptlang.org/tsconfig/outDir.html)
  only with explicit local `rootDir` and `outDir`. Accept JSON comments and
  trailing commas, literal files and simple include/exclude globs. Explicit
  files take precedence over exclusions. Preserve subdirectories and map
  TS, MTS and CTS to JS, MJS and CJS. Require a supported JSX mode for TSX.
  Preserve normal local module resolution first. Infer only unique outputs
  for exact relative specifiers. Ignore declaration files, disabled or
  declaration-only emit, inheritance, project references, mixed JS input
  and bundled output. There is no alias resolution or type checking.
- Parse Rust syntax for plain top-level external modules, literal
  `include!`, `include_str!` and `include_bytes!` (also inside `concat!`),
  [Cargo binary names and manifest paths](https://doc.rust-lang.org/cargo/reference/environment-variables.html#environment-variables-cargo-sets-for-crates).
  Resolve binary names from the nearest package's default `src/main.rs`
  or explicit binary path. Match manifest-relative script concatenation
  only in `.arg` and `.args` calls. Restrict script links to local web,
  Python and Rust paths. Skip attributed modules, ambiguous module files,
  escaped and raw strings and arbitrary macro nesting. A common binary
  can make every test using it a candidate. Rust contributes dependency
  sites only. No Rust coverage or semantic analysis is implied.
- Unsupported layouts yield no inferred mapping. Rust syntax errors make
  review incomplete and abort an index refresh. A previously resolved
  link lost on the candidate can produce `change.missing-module` even
  when only metadata changed. Recompute impact from changed links and
  both trees. Static behavior remains unverified. A link does not establish
  that an output exists, a test ran or a requirement passed.

## Bounds and compatibility

Retain existing snapshot limits. Limit each include or exclude list to
64 patterns of 256 bytes each. Limit TypeScript mapping to one million
candidate visits and 64 MiB of mapped path pairs. Refuse more than 256
binary declarations per manifest or 50,000 Rust links per file. Search
up to 64 ancestor directories for Cargo metadata.

Index version 1 stores metadata digests with empty facts and Rust import
names prefixed by `mod:`, `bin:`, `include:` or `manifest:`. Keep the
database private. Recompute mappings from current bytes on every refresh
and relink cached facts without persisting config contents. No migration
is needed. An older binary drops newly selected files on refresh. Expect
new snapshot IDs and file counts. Rerun inspection before compiling rules.

Use the MIT-licensed `tree-sitter-rust` grammar for structural dependency
sites. Reuse locked `serde_json` and `toml` (MIT OR Apache-2.0) for parsing
and `globset` (MIT OR Unlicense) for bounded path matching.

## Verification

Run the graph and adapter tests, CLI index, inspect and review tests,
`make check-index` and the shared import suites in AGENTS.md. The
[fixture](../../fixtures/build-links) keeps generated files out of the
checkout. Replay the original change with
`alchemi review . --base 219b439 --head 10c90d9 --format json` in a
clone with both commits.

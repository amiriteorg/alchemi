# ADR 0089 — Swift test paths across XcodeGen source directories

## Context

A test bundle can compile selected implementation files alongside its tests.
A directory lookup misses those calls. A repository-wide lookup can select a
different target's implementation. The [fixture](../../fixtures/xcodegen)
has two declarations of `Point`. Only one is in the caller's target.

## Decision

Read the [XcodeGen source list](https://github.com/yonaskolb/XcodeGen/blob/master/Docs/ProjectSpec.md#sources)
from the same static snapshot as the Swift files. Accept a named project in
`project.yml` or `project.yaml` and a `bundle.unit-test` target with one
literal Apple platform and a list of strings or path-only mappings. Match
Swift files and directory descendants relative to the manifest. Deduplicate
paths per target. Never invoke XcodeGen, read outside the supplied map,
load includes, expand variables or evaluate scripts.

Skip documents with aliases, anchors, tags, merges, duplicate keys, multiple
documents or includes. Skip targets with templates or unsupported source
entries such as exclusions, absolute paths, globs and parent traversal.
This models declared membership only. Build settings, conditional compilation,
generated sources, linked frameworks and overload resolution remain unverified.

- A direct call can link to one top-level function or type in the same
  test bundle. Nested, private and fileprivate declarations cannot supply
  cross-file targets. A second matching symbol blocks that name. Same-file
  lookup comes first. Files in multiple bundles can receive calls but
  cannot forward them into a different file.
- Files outside those bundles retain the directory heuristic among
  themselves. Unsupported projects may therefore still have same-directory
  candidates. Static links are never evidence that a test ran.
- Use `saphyr-parser` to validate YAML structure and inspect events before
  constructing a bounded tree. The parser and new transitive crates
  `arraydeque`, `thiserror` and `thiserror-impl` offer MIT or Apache-2.0
  licensing. Ignore manifests above 256 KiB, 16,384 events, depth 32 or
  256 targets. Limit each target to 256 source paths of up to 1,024 bytes.
  Stop analysis on budget exhaustion across the snapshot, with a limit of
  100,000 source entries and directory matches together and a 64 MiB
  estimate for target symbols.

## Compatibility and rollback

Index, inspect and trace identities now cover the new manifest paths.
Runtime selections are unchanged. The version 1 index adds an optional
`swiftModule` marker on eligible symbols. An absent marker defaults to false.
The SQLite digest prefix `swift-scope-v1:` forces older Swift rows to
reparse once. Rebuild membership and relink on every invocation, even
with a warm cache. Reverting the change also invalidates those Swift rows.
The trace format, MCP arguments and exit codes stay the same.

## Verification

Run the [trace suites](0086-test-paths.md), graph tests and index, inspect
and MCP fixtures. The pinned Git path must ignore dirty manifest edits.
Check cache invalidation when a manifest is removed, distinct same-name
types, unsupported source options and overlapping owners. Type-check
the two synthetic groups separately on macOS. Leave application builds
and XCTest execution in the isolated runner.

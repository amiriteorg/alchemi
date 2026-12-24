# ADR 0085 — Local workspace exports in test impact

[ADR 0242](0242-names-to-sources.md) now covers which names lead to a package. It
follows pnpm workspaces, conditions, stars, `main` and more kinds of local links.
The rules here for pinned manifests in nightly CI and challenges still apply.

## Context

A monorepo test can import a sibling package by name. Relative resolution
alone loses that test from change impact and can produce an incorrect
`testing.no-import` advisory. A matching directory or an installed dependency
alone is insufficient evidence of a source link.

## Decision

Read the root `package.json` workspace array and match explicit directories
or whole-segment stars against selected package manifests. Use the nearest
manifest as a boundary, including nonmembers. Require one named member,
an explicit `workspace:*`, `workspace:^` or `workspace:~` dependency in
dependencies, devDependencies or optionalDependencies, or a reference to
the member's own exports. Conflicting declarations stay unresolved.

Follow a string root export or an exact subpath mapped to a relative
web source file. Reject traversal, declaration targets, installed package
paths, duplicate package names, conditional targets and wildcard expansion.
Do not infer a directory index, consult a registry or interpret scripts.
An import with an explicit target that disappears can produce
`change.missing-module`. Arbitrary bare imports never generate relative
path warnings.

Static Git reviews resolve both snapshots independently. Index and inspect
use the same graph. Index entries retain syntax sites, including type
references useful for change impact, and relink from current manifests.
Review excludes explicit type-only package imports and re-exports from
test reach. Static reach says nothing about inclusion in a particular
runner, whether a test ran or whether it checked the right answer.

In nightly CI and committed challenges with an approved workspace, reuse
the pinned manifests for static links only. Do not select additional
sources, run new commands or stage any new files. Keep the existing plan,
image, snapshot IDs and independent acceptance inputs. Without a plan,
runtime reviews retain ordinary relative resolution.

## Bounds and compatibility

Use the existing project file limits, at most 64 patterns of 256 bytes,
64 ancestor directories and 256 export keys per package. Limit package
names to 214 bytes, specifiers and targets to 1024 bytes and path segments
to ASCII letters, numbers, underscores, dots and hyphens without a leading
dot. Unsupported layouts can still cause missed links.

The v1 report shape and exit codes stay unchanged. Static snapshot IDs
and file counts can change because the index now includes package
manifests and static Git review includes nested manifests. Store empty
facts and content digests for manifests. Never store their bodies in
the index. Older versions drop the extra entries on refresh. Rebuild
the index and rerun inspection when rolling back.

## Verification

Run the suites in AGENTS.md. Cover changed and missing targets, cache
reuse, package boundaries, registry versions, type-only controls, an
isolated Node self-reference and a specialist citation. Compare both
modes on the same committed tree with a pinned workspace. Verify unchanged
behavior results separately from the reduction in static advisories.

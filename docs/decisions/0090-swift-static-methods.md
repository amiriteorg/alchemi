# ADR 0090 — Swift static methods and qualified rules

## Context

The [geometry fixture](../../fixtures/swift-static) defines two methods
named `area`. Ignoring qualified calls hides the only path between the
test and `Size.swift`. Looking up just the method name could select the
wrong declaration or make a local rule match a different type.

## Decision

The Swift adapter records the receiver of a simple `Type.method()` call.
The type must start with an uppercase letter. Withhold the receiver if
the same spelling appears as a possible binding in the file, including
parameters, local patterns, type aliases and generic parameters.
Do not infer instance types or follow optional, forced or chained access.

The graph resolves a unique visible top-level type and a unique visible
`static func` in that type or a simple top-level extension. Use the same
[unit-test membership](0089-xcodegen-test-links.md) as direct calls,
falling back to the directory among unassigned files. A shared file
cannot forward a qualified call across bundles. Never pick an overload.
The target line is the method declaration, not the type declaration.
A method in a separate extension file points to that file.

These are syntax candidates. This deliberately misses some legal calls,
including lowercase type names, aliases and generic specializations.
Other modules, conditional compilation, argument labels, all forms of
shadowing and visibility across build configurations are outside this
analysis. Only a compiler can determine actual dispatch.

## Inspection and local rules

The Apple pass can now cite a static helper that contains `Thread.sleep`
when an explicit `@MainActor` function calls it. Withhold evidence for
two declarations sharing the same file, name and line. Use the qualified
name for the new citation and finding identity. Keep source and names out
of model requests.

For accepted qualified findings, the [compiler](0052-rule-compiler.md)
emits a distinct `main-actor-static-call` shape and a symbol such as
`Worker.wait`. Validate both ASCII identifiers separately before generating
controls. Match only that qualified spelling within the same syntax
context. A local rule is a reminder to review the current implementation.
It cannot establish that the current method still blocks. Bare rules keep
their existing identities and match only bare calls. MCP previews remain
read-only and installation is explicit and create-only.

## Compatibility and rollback

The index adds optional `swiftType` and `swiftMethod` fields on declarations
and `swiftReceiver` on calls. A qualified call retains `direct: false`.
The digest prefix `swift-scope-v2:` invalidates older Swift syntax rows once
without changing source identity. The trace and MCP trace schemas are
unchanged. A static method step still has kind `swiftCall`.

Upgrade CLI, review workers and MCP together before using new patterns.
Older readers reject the unknown shape. Remove newly installed qualified
rules before rolling back readers. A reverted indexer reparses the Swift
rows. Existing rules need no conversion.

## Verification

Run the Swift adapter, trace, index, inspect, scan and rules tests plus
the integration suites specified in AGENTS.md. Exercise overloads, stale
rows, same-line ambiguity, shadowing, unrelated types, static extensions
and MCP controls. Compare the old and new CLI on a disposable cache and
a copy of a bare rule. Type-check only the synthetic Swift fixture on the
host. Keep project compilation and execution inside a disposable guest.

# ADR 0109 — Resolve exact workspace imports in Node function cases

## Context

An offline image can link a workspace package to a directory in the
snapshot. Its nested manifest is available only to the
[workspace npm checks](0072-nightly-workspaces.md). An independent
function case may then fail during import even when npm tests pass.
[Static export resolution](0085-workspace-links.md) alone cannot
authorize an entry point for execution.

## Decision

Allow an optional top-level `nodeImports` object in version 1 contracts.
A nonempty map requires Node function cases and an explicit absolute
`--spec` outside the project. The operator reviews each source entry point.
The map participates in contract hashes and snapshot identity. Scheduled
jobs pin the entire contract. Git comparisons use the same mapping for
both snapshots and require each target independently.

* Accept at most 32 unique exact `@scope/package` keys up to 214 bytes.
  Components use lowercase ASCII letters, digits, dot, underscore or
  hyphen. Reject leading dots and `node_modules`.
* Values are visible relative source paths of at most 512 bytes using
  ASCII letters, digits and `@_./-`. Accept js, mjs, cjs, ts, mts and cts
  extensions. Reject declarations, hidden paths, empty components,
  traversal and node_modules, target, dist or coverage directories.
* Require each target in the existing source selection. Never read an
  additional project file, create a link, install dependencies or
  forward expected results. A missing target prevents a verified call.
* The fixed guest registers a synchronous [Node module hook](https://nodejs.org/api/module.html#moduleregisterhooksoptions)
  before importing the entry point. For parents inside the work directory
  only, forward matched names to Node as absolute paths in that directory.
  Leave all other requests, including subpaths, to ordinary resolution.
  Language and module format support depend on the operator's image.

Use the same call path for function examples, scaling, comparisons,
bisect and function regression recording. HTTP, browser, npm and native
test stages retain their own resolution. A generated native assertion
must still pass the independent replay checks. This tests the operator's
selected entry point. It gives no assurance about the deployed package's
export map, installation or publishing configuration.

## Protocol and compatibility

For mapped calls the parent guest prefixes successful replies with
`node-imports/v1:`, the lowercase SHA-256 of the compact sorted JSON map
and a newline. Keys are scoped ASCII names, so serialization preserves
the same order in Rust and Node. The CLI verifies this prefix before
decoding the ordinary reply. A guest that ignores the map cannot return
an accepted success. The receipt confirms protocol support. It cannot
establish which imports ran or protect against an untrusted guest image.

Older CLIs reject the new field. Update fixed guests and choose a Node
runtime with registerHooks before enabling it. An absent or empty map
preserves the prior request, reply and serialized contract. Remove the
field and reapprove any scheduled digest to roll back. No stored evidence
requires migration.

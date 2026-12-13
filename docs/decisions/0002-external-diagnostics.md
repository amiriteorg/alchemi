# 0002 · Combine compiler and report diagnostics with local syntax checks

The syntax adapter cannot tell whether a value has the right type. Projects also produce scanner reports in different formats. The CLI should combine these results without making the default scan depend on Node, services, or a project's installed packages.

## Decision

Keep file discovery and process execution in the CLI. A caller can explicitly choose a trusted TypeScript compiler module. The embedded Node script uses the compiler API to get structured, one-based positions and diagnostic codes, skips emission, and omits messages that might contain literal values. Parsing human-readable compiler output would depend on locale and formatting. No package is resolved automatically from the scan root.

Support offline imports of existing Gitleaks, Semgrep, and OSV-Scanner JSON. Running those tools automatically would add environment, configuration, and network dependencies. The caller owns scanner invocation and report freshness. Alchemi cannot verify which revision a report describes.

In the adapters crate, Serde selects just the fields needed for each report. Both Serde and serde_json were already locked in the workspace under MIT OR Apache-2.0. No new Rust package is required. TypeScript is an optional user-supplied runtime, tested with 5.9.3 under Apache-2.0.

A diagnostic's path is a lookup key. Only the CLI's own file walk can supply a file to scan. An unmatched key stops the scan, including when a link or an ignore rule hides the file. An existing unchanged file is valid but omitted in diff mode. Each selected file contributes its external results and, for supported web sources, syntax findings.

## Compatibility and trust

The JSON and SARIF representations and exit codes stay the same. In the unpublished Rust core, rule IDs and evidence are now owned strings to support dynamic tool codes. Import IDs use the normalized path, tool rule, sanitized evidence and occurrence in source order. They are independent of line numbers. Reordering identical matches, changing columns in TypeScript or upgrading a dependency can change the association.

The compiler runs with the caller's permissions. Clearing inherited environment variables, limiting time and bounding output reduce accidental exposure and resource use. They do not isolate untrusted compilers or project configuration. A compiler can read dependencies and extended configs beyond the scan root. Use trusted projects and tools. Reports omit raw matches, author details, and free-form messages. Paths, rule identifiers and package metadata may still be sensitive.

## Verification and rollback

Run `make check` and the optional real compiler test in the README. Fixtures cover secret omission, incomplete input, out-of-scope paths, ignored files, stable IDs, diff selection, and a type error that disappears after a correction. Stop supplying the optional flags to return to the original syntax-only scan. No data migration is needed.

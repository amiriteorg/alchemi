# 0001 · Start with a deterministic local scan

Implemented for the first CLI milestone.

## Context

An editor needs short feedback on a changed file. A build job needs stable identifiers and a portable report. Both need the same result without uploading source or running a project's installation scripts.

## Decision

Use three Rust crates. The CLI owns file selection, Git, errors, and serialization. It calls the analyzer adapter with source text and a relative path. The adapter owns the Tree-sitter grammars and syntax rules. Both depend on the core types, configuration parser and fingerprint function. Core has no adapter or CLI dependency. The core manifest test guards this boundary.

Tree-sitter adds native compilation and grammar updates. It distinguishes syntax nodes from comments and quoted examples, which line matching cannot reliably do. Running a project's test runner or compiler would require installed dependencies and a separate execution trust decision. A daemon and persistent index would add state before we have measured a need for either.

The CLI validates configuration, resolves a diff revision to a commit, and intersects Git's names with normal file discovery. It never uses a name from Git to open an arbitrary path. It reads supported inputs as bounded UTF-8 text. Output omits source snippets and includes matched rule evidence. A failed parse prevents a partial report from being consumed as a clean scan.

## Limits and verification

Treat source, filenames and configuration as input. Use a trusted Git executable and checkout for diff mode. Git configuration, concurrent filesystem changes, and resource exhaustion across many files are outside this first version's isolation guarantees. Configuration can suppress findings, so review policy edits alongside source changes.

Run `make check` for fixtures, duplicate fingerprints, Git changes, symlinks, size limits and invalid input. The verified patch type checks proof fields, but there is no sandbox verifier or patch producer in this milestone.

There is no service or stored state to migrate. Roll back by restoring the previous binary or removing the CLI invocation. Keep the report format and fingerprint version under test before introducing new consumers.

# 0003 · Local MCP tools over stdio

## Scope

A coding client needs to inspect current changes, explain one finding and check the effect of a proposed edit without granting a tool permission to edit files or run a project's build. The first server exposes the built-in syntax checks against HEAD. It does not expose a network listener, general command runner, external compiler, imported reports or repository switching.

## Decision

Use the TypeScript MCP SDK for protocol negotiation, discovery, validation and cancellation. The server accepts an absolute Git root and optionally an absolute Alchemi binary path only at startup. Each scan or preview calls the Rust CLI's internal `mcp-request` operation via a fixed argument list and JSON on stdin. The CLI uses the same Git selection, ignore rules, config and syntax adapter as `scan --diff HEAD`. Paths supplied by the caller only narrow that selection. Explanations use the last scan in memory.

A separate native implementation of the protocol would remove Node but duplicate client compatibility work. Calling the ordinary JSON scan directly would force TypeScript to open files and reimplement patch validation. The small private bridge avoids both. Starting a new CLI process per request provides isolation of parser state at the cost of startup and file discovery on each call.

The SDK and Zod provide protocol and schema validation (MIT). TypeScript compiles the service (Apache-2.0) and Node types check the runtime interfaces (MIT). The npm lockfile pins the dependency graph. Its license metadata also includes ISC, BSD-2-Clause and BSD-3-Clause. The CLI now directly uses Serde (MIT OR Apache-2.0), which was already in the Rust lockfile.

## Trust boundaries

The user chooses a trusted checkout, Git configuration, Node executable and Alchemi installation. Git can use configured filters. Concurrent malicious filesystem changes and a compromised host are outside this isolation model. A client sees finding metadata, including paths and symbols, and may forward it to its own model. The server never returns source text, the submitted diff, or raw compiler or Git logs. Input data is never interpolated into shell commands.

The SDK caps its read buffer at 512 KiB. Only one CLI operation runs at once, with a 30-second timeout and a 1 MiB output limit. Over-limit scans return errors rather than incomplete findings. The session caches at most 200 findings. A new accepted scan clears the cache, even if the CLI then fails. Rechecking an edit requires the original source and effective policy fingerprint. Checks fail if the file leaves the diff.

The strict patch reader accepts one existing file with exact hunk coordinates and context. It has no write or execution step. It rejects fuzzy application, additional files, renames and binary patches. Reported resolution is conservative. The original location must be touched, the ID must disappear and the number of matches for that rule must decrease. Duplicate occurrences can still produce ambiguous IDs. Counts describe only that file's built-in checks. No result constructs a VerifiedPatch. Full verification requires a future isolated build and test runner.

## Verification and rollback

Run `make check-mcp` after installing the locked npm dependencies. The SDK client tests launch the compiled server in disposable Git repositories and exercise all three tools, invalid inputs, stale state, report limits, duplicate findings and checkout preservation. Rust unit tests cover hunk parsing. Remove the client entry and stop the process to roll back. There is no persistent service state.

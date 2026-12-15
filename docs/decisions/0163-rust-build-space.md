# ADR 0163 — Observe space left by failed Rust builds

A compiler can stop before collecting tests even when the guest records
no memory kill. Build artifacts share a fixed temporary filesystem.
Tell operators when both builds left that filesystem nearly full.
Preserve the [existing verdict and memory checks](0117-rust-build-memory.md).

## Guest and host

The fixed guest samples available build blocks with `statvfs` before
compilation and again on a nonzero command exit. Require all blocks
free at the start, the same recognized capacity at the end, and
consistent available and free block counts. A final free fraction of
at most one percent is an advisory threshold. It allows for partial
cleanup. The guest sends only `lowSpaceLimitMiB` on `buildUnavailable`.
The CLI validates 1024 MiB for the standard profile and 3072 MiB for
large, lean and release profiles.

This observation cannot establish an out-of-space error. A build script
can create files deliberately. Cleanup may remove temporary objects
before the final sample. Missing readings, timeouts and compiler prose
provide no evidence. Keep free bytes, counters and compiler output
inside the guest. Keep the existing transport, resource caps, snapshots
and exit codes. Never increase a limit or retry automatically.

## Readers

Validate each attempt before summarizing. Report `buildLowSpace` with
`phase` and `limitMiB` only for matching storage observations within
one image and one phase. Evaluate memory evidence independently. A
single storage observation cannot suppress two memory events, or
vice versa. Keep the original result visible during a guard probe or
ignored replay. Test failures take priority over resource advice.

## Verification and rollback

Run the [0161 suites](0161-ignored-rust-tests.md). Check old receipts,
invalid limits, mixed observations and multiple images. In the Docker
fixture, reserve temporary space and deliberately stop a build with
8 MiB left. Confirm two observations and exit 2. Test an ordinary
compiler failure containing misleading resource messages separately.

This is an optional version 1 field. Older strict readers reject it.
Upgrade MCP, the worker and the offline inbox together before replacing
the CLI. To roll back, restore the previous CLI first, regenerate
receipts, then restore older readers. No approval changes are needed.

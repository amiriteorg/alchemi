# ADR 0049 — Swift compiler and index observations

## Context

SwiftPM manifests, build plugins and Xcode phases can execute project code.
A source-only linter cannot observe the compiler's concurrency checks or
which declarations appear unused in a particular build. Keep the existing
Linux checks available independently of a Mac.

## Decision

Add an opt-in `swift-build` operation to the [disposable Mac worker](0048-sandbox-runners.md).
The operator selects a pinned guest, a root Swift package or a project and
scheme, a destination and optional Periphery analysis. No project controls
the host executable, endpoint or compiler command. A Linux guest or missing
companion cannot substitute for this stage. Other live analyzers require
their own invocation. The host never evaluates a submitted manifest.

The CLI takes a bounded snapshot of eligible regular files under the selected
root using the usual ignore rules. The allowlist in
[local.rs](../../crates/alchemi-cli/src/analyzers/local.rs) includes Swift,
C-family and Metal sources, project and scheme data, package pins, selected
interface files, metadata and assets. Hidden paths, build products, Pods,
Carthage, user settings and symlinks are excluded. Limits are 4,096 files,
2 MiB per file and 16 MiB including paths. Swift sources must be UTF-8.
Missing resources, unsupported layouts and unavailable dependencies can
prevent the build. Use a self-contained target with all dependencies available
offline. Do not put credentials in the selected files or image.

The guest makes a fresh scratch build with complete strict concurrency checking
and indexing enabled. Xcode uses Debug, a generic macOS or iOS Simulator
destination, and disables signing. It receives no provisioning credentials.
Only location-bearing Swift source warnings use the compiler adapter. It
recognizes diagnostic identifiers for selected concurrency, deprecation and
unused value cases and falls back to a general warning. Build settings,
non-Swift warnings, notes and unbuilt targets are outside coverage. A failed
build, including a Swift 6 concurrency error, is incomplete. Raw compiler
output stays in the guest and is capped at 8 MiB.

A matching index requires a fresh units directory containing a file and at
least one record matching a unique submitted Swift basename other than the
root manifest. This is a minimum check. It cannot establish complete target
coverage or authenticate a build against malicious guest code. The optional
[Periphery 3.8.0](https://github.com/peripheryapp/periphery/releases/tag/3.8.0)
integration reuses that index to flag unused declarations. This
[MIT-licensed version](https://github.com/peripheryapp/periphery/blob/3.8.0/LICENSE.md)
is operator-supplied. Alchemi bundles no Periphery binary or service client.
The independent JSON import checks each location and known hint. An empty
import contributes no findings or coverage evidence.

The host binds a versioned reply to SHA-256 of the entire request, checks
strict mode, tool selection, selected file membership, locations, duplicates
and allowed diagnostic kinds, then rechecks the input snapshot. Periphery
JSON and the final reply each have a 2 MiB limit. Time limits are 300 seconds
for the guest build and analysis and 420 seconds overall including boot and
image checks. An incomplete stage exits 2 without a partial scan. Findings
are static observations. No behavior, dead-code removal or patch is verified.
Build scripts may suppress or fabricate diagnostics within the VM. Never
treat the digest as remote attestation.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test swift_build --test backends`
and `cargo test --locked -p alchemi-adapters -p alchemi-sandbox`. On Apple
silicon, run `make check-macos-vm` with `ALCHEMI_TEST_PERIPHERY` set to the
trusted executable. Only fixed synthetic inputs compiled into the tests may
run on the host. This exercises the real SwiftPM and Xcode compilers, the
index reader, diagnostic normalization, frame checks and invalid base cases.
Use [the VM procedure](../../tools/macos-vm/README.md) to run
`make check-swift-build` separately. The live test requires six findings
with specific lines from a pinned guest. Omit the new flags to disable this
path. Existing scanner reports and default scans are unchanged.

# ADR 0053 — Repeated Xcode tests in disposable guests

## Context

A Swift build can produce an index without exercising an assertion. Xcode
schemes may include untrusted build phases, package manifests, plugins, test
code and UI automation. A successful process exit by itself cannot show that
any tests ran. Keep the existing scan and audit outputs stable and expose a
separate experimental CLI command.

## Decision

Use an operator-selected scheme, project or root package, and a pinned
[Mac VM](0048-sandbox-runners.md). Snapshot the [Swift build
inputs](0049-swift-build.md) plus visible `.xctestplan` files with the same
exclusions. The operator chooses a macOS run or up to three distinct simulator
device types on one iOS runtime. Run each destination twice, sequentially.
Each attempt uses a new VM clone, derived data directory and result bundle.
For iOS, create a new simulator inside the guest, wait for boot, set and read
back the requested appearance and content size, then target that UUID.
Delete the device on return and dispose of the guest even on failure.

Append wire operation 11 without renumbering earlier stages. The guest accepts
the source map, scheme, optional project, destination and attempt number.
It runs a fixed Debug test action with signing, parallel tests, automatic
package resolution and package updates disabled. Reconcile the process exit
with both the summary and test tree from `xcresulttool get test-results`.
Require a single plan and configuration, matching platform and simulator ID,
consistent outcome counts and 1–10,000 distinct case URLs. A failing
assertion may produce exit 65. An empty bundle or build failure cannot
supply successful evidence. Unknown node types, retries and parameterized
trees without individually supported identities remain unverified.

The version 1 reply binds the exact request with SHA-256. It carries sorted
SHA-256 test URL IDs, bundle kind, case status, elapsed milliseconds rounded
up and optional relative Swift failure locations. Discard console output,
device UUIDs, names, assertion text, attachments and screenshots. Paths may
still identify source files. A hash provides correlation, not confidentiality
or authentication. Reject malformed or oversized replies, unexpected fields,
duplicate IDs and out-of-snapshot locations. Recheck all eligible inputs
before printing any report.

Only the host evaluates the minimum count, UI requirement and time budget.
The report snapshot ID binds ordered request digests, the image and policy.
A failed case or exceeded time limit fails even if the other run passes.
Otherwise missing coverage, skips, expected failures, a changed identity or
bundle kind between attempts or destinations leave the result unverified.
This identifies differences across two samples without inferring their cause.

## Limits and rollback

Allow 300 seconds inside the guest and 420 seconds including boot per attempt.
The compiler stream is bounded at 8 MiB. Each structured tool output and the
guest reply are bounded at 2 MiB. Use a disposable guest with a working
Xcode user session. A boot daemon alone may lack access to CoreSimulator
or UI automation. A pinned guest isolates the host, but code running as the
test user can influence artifacts. An all-pass report covers only the cases
observed. It cannot certify assertion quality, app behavior, accessibility,
visual fidelity or App Store readiness. Device-dependent test selection may
require separate invocations.

Install matching CLI, host and guest builds and record a new pin. To roll
back, restore the previous set and its original pin. Existing scan reports,
other worker operations and checkout contents need no migration.

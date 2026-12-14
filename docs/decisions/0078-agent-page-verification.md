# ADR 0078 — Let an agent reproduce a generated-page finding

## Decision

An agent reading [a page report](0074-render-inbox.md) needs to know
whether its proposed commit resolves that same failure. Offer a separate
[opt-in MCP tool](../../README.md#let-an-agent-verify-a-proposed-page-fix).
Keep the inbox read-only and preserve the static warnings. Reuse the
[committed comparison](0077-page-fix-proof.md) for all Git access,
selection and execution. This tool cannot update a branch, publish a
comment, approve a patch or write a new inbox pin.

## Execution boundary

Require an operator-selected repository, brief, report and digest plus
a separate plan path, two immutable image IDs and absolute Docker socket
at startup. Reject partial settings with exit 2. Page settings do not
enable other execution. The caller supplies only the full candidate SHA-1
and the approved report digest. The digest identifies a report and is
neither a credential nor an attestation. The operator must independently
review its origin, plan and image selections.

Read the external files again on every call. Match the brief head and
the report digest. The plan must be an external regular file under the
CLI's 2 MiB limit. Match its exact digest against the approved report.
Pass this digest to the CLI, which independently hashes the bytes it
will parse before reading Git or starting guests. This closes the gap
between the server reading the plan and the CLI opening it. The CLI
also rechecks the plan after both runs. Revalidate approval after the
child returns, including the report digest and brief head. This cannot
detect a temporary replacement restored between reads. No external
file can supply execution arguments beyond the pinned plan contents.

Use the existing single-request limit, cancellation signal, minimal
environment and 1 MiB child response limit. Bound the command to 15
minutes, with no automatic retries. A slow plan can time out before
all its isolated stages complete. The caller may also impose a shorter
deadline. A timeout, missing commit, invalid scope, unavailable report
or inconsistent comparison returns an error without cached results.

## Evidence

Require a failed approved report with both attempts and complete
observations, including controls and budget samples. Check journey
counts, viewports, step completion and assertion counts against the
plan. Match each reproduced failure to the original page digest, size,
issue identities, accessibility observations and stable visit evidence.
Allow measurements such as timings and overflow size to vary within a
repeated outcome. Require the same images, plan and limits on both
sides. Reconstruct the outcome and match the CLI exit code.

Return the original report digest, changed file count and two fresh
summaries. Use fixed local guidance and omit source, targets, plan text,
logs and raw report prose. A different original failure or incomplete
evidence yields no comparison. Only the exact committed snapshots and
selected journeys are covered. Stale inbox warnings still apply to the
historical context. Local changes and patch approval remain unverified.

## Verification and rollback

Run the ADR 0077 suites, `make check-mcp` and `make check-render-mcp`
with the local Python and browser images. Check live passing and failing
commits, a dirty checkout and unrelated changes. Use a stand-in for a
deterministic report rotation during execution. Remove the four page
startup arguments before reverting. Older clients keep the existing
inbox schema. No database or dependency change is required.

# 0035 · Verify that an edit survives reload

Accepted

## Context

The [draft editor](../../fixtures/save-draft) with its
[save handler](../../fixtures/checklists/draft.patch) passes a
[controlled change](0034-browser-transitions.md). The user sees “Saved”
after clicking. The title still disappears on reload. A storage inspection
alone would miss this behavior.

## Decision

In a version 1 browser journey, a `fill` step may set `verifyOnReload` to
`true`. In [Markdown](0032-browser-checklists.md) append exactly
` and verify on reload` after the quoted value. Omission or false preserves
existing behavior and serialization. Reject null, incorrect types, blank
samples, more than four marked steps and later fills of the same declared
target. Different selectors can still name the same element. Use a distinct
sample for each field. Each journey still needs a visible text assertion.

Use one [isolated browser](0006-browser-journeys.md) per primary viewport.
A marked field must resolve uniquely, be visible and pass the center hit
check. Support textareas and input types text, search, email, tel and url.
The driver checks three conditions.

1. Immediately before filling, the current value differs from the sample.
   A prefilled answer cannot earn a pass.
2. On completion of the steps, visible assertions and page measurements,
   the field on the original entry URL holds the exact sample.
3. Reload the same tab once for all marked fields. After a successful
   response, load and two animation frames, resolve each target again on
   the same URL. Compare its value exactly, including whitespace.

The driver only needs the original fill input. It never supplies that input
to the reloaded document. It returns step numbers and comparison flags.
The host checks their number, ordering and completeness. Metrics and axe
describe the primary flow. Errors, blocked requests, assets and overflow
also cover the reload. Keep the existing browser deadline and execution
slot count. A [transition replay](0034-browser-transitions.md) clears
reload flags and omits the trigger. Its purpose is to test the indicator.

## Contract and limits

A marked journey includes `selectors` and ordered `reloadChecks`. Each
check has a one-based `step` plus `distinctStart`, `beforeReload` and
`afterReload` statuses. The corresponding checklist step includes
`verifyOnReload: true`. MCP checks consistency with step order, viewport
coverage and the journey status. The explicit draft contains inputs.
Evidence omits field contents.

Static and stopped journeys leave reload checks unverified. Missing
reload evidence prevents a pass. Observed mismatches are blockers.
A failed action or another confirmed failure takes precedence over
incomplete evidence. Audit exits stay 0 for pass, 1 for failure and
2 for incomplete or invalid input. Repairs require a reproduced failure
and two successful candidate audits.

This is a sample of one reload in one tab. Autosave, browser restoration
and session storage can all satisfy it. It cannot establish that a click
caused the write, that later asynchronous updates preserve the value, or
that data is durable across sessions. Test several distinct inputs to
reduce the chance of a hardcoded response.

[ADR 0036](0036-browser-restart.md) adds an optional second observation
after closing and relaunching Chromium.

## Verification and rollback

Run `cargo test --locked -p alchemi-cli --test persistence`,
`make check-persistence check-transitions check-browser check-scenarios`,
`make check-repair check-mcp` and the
[walkthrough](../../README.md#check-that-a-saved-edit-survives-reload).
No dependency or storage changes. Upgrade CLI and MCP together. Older
versions reject the new syntax. Remove the flag or suffix to return to
checking the original flow alone.

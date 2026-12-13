# 0036 · Verify an edit on a new browser visit

Accepted

## Context

The [session-only editor](../../fixtures/checklists/session.mjs) restores a
saved draft during the [same-tab reload check](0035-reload-checks.md).
A new browser visit loses it. Applications that promise to keep work
between visits need a separate observation.

## Decision

Add an optional `verifyOnRestart` boolean to version 1 browser fills and
the exact suffix ` and verify on restart` to [checklists](0032-browser-checklists.md).
The restart option includes the reload check. Reject two true flags on
one fill. A journey can mix both kinds of fills within the four-field
limit. The distinct start, exact match, supported field types and
visibility rules from ADR 0035 apply throughout.

For a marked journey, launch Chromium with a persistent context in
`/work/profile` on the existing disposable container's private tmpfs.
All viewports, controls and subsequent runs start with independent
profiles. Keep the current sandbox settings, timeouts and slot budget.
Continue to use an ordinary browser context for all other journeys.

1. Run the existing journey including the same-tab reload. Require a
   complete reload sample before trying a restart.
2. Close the persistent context, shutting down the first browser. Launch
   Chromium again using the same profile. Require a blank start, install
   the same offline routing and event handlers and open the original
   URL. Never replay a fill, save, expected answer or storage export.
3. After load and two animation frames, re-resolve just the fields marked
   for restart and compare the exact values. One restart covers the group.
   Include the new visit in page errors, blocked requests, loaded assets
   and maximum overflow. Performance and axe still describe the primary flow.
4. For a [change assertion](0034-browser-transitions.md), run the separate
   control in the same profile mode with an empty profile. Omit the
   trigger and both revisits.

This measures a normal shutdown followed by one new visit on the same
device. It cannot establish crash recovery, long-term retention, a server
write, cross-device sync or which action caused storage. Use a distinct
sample each time and separate tests for those promises.

## Evidence and compatibility

Add `afterRestart` only to the corresponding `reloadChecks` entries.
A field missing, hidden or different on the new visit produces a
`browser.restart` blocker. Missing or partial samples stay unverified
and prevent a pass. Existing failures take precedence. No raw field
values, profile paths or saved contents appear in this evidence.

The checklist step records `verifyOnRestart: true`. MCP checks both
viewports, step order, observation completeness and status. Repair
verification repeats the whole journey twice with separate profiles.
Audit exit codes are unchanged. Upgrade the CLI and MCP together.
Omit the flag for existing contracts or switch to `verifyOnReload` to
limit verification to one tab. No new dependency or host storage.

## Verification

Run the [walkthrough](../../README.md#check-a-new-visit-after-restarting-the-browser),
`cargo test --locked -p alchemi-cli --test persistence`,
`make check-persistence check-transitions check-browser check-scenarios`
and `make check-explore check-repair check-mcp`. Tests include mixed
fields, a session-only failure, a verified fix and errors and requests
that occur only after a restart.
